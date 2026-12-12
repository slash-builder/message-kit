//! Portable Unix local-bus socket layer (folded from `localsock`).
//!
//! Linux and Android support `AF_UNIX SOCK_SEQPACKET` natively, which gives
//! message boundaries and `SO_PEERCRED` directly via `tokio-seqpacket`.
//! macOS and BSD kernels return `EPROTONOSUPPORT` for `SOCK_SEQPACKET`, so
//! those platforms — and Linux/Android builds with the optional `force-stream`
//! feature enabled — run over `AF_UNIX SOCK_STREAM` with a 4-byte big-endian
//! length prefix before each framed `Envelope`.
//!
//! Both backends carry the exact same protobuf `Envelope` bytes and present
//! the same internal `Listener` / `Socket` / `MessageInfo` / `Cred` surface to
//! `crate::router` and `crate::messenger`.

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(feature = "force-stream")
))]
pub(crate) use seqpacket::{SeqListener as Listener, SeqSocket as Socket};

#[cfg(not(all(
    any(target_os = "linux", target_os = "android"),
    not(feature = "force-stream")
)))]
pub(crate) use stream::{StreamListener as Listener, StreamSocket as Socket};

/// Result of a single `Socket::recv` call: byte count written into the
/// caller's buffer and whether the frame was truncated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MessageInfo {
    bytes_read: usize,
    truncated: bool,
}

impl MessageInfo {
    pub(crate) fn new(bytes_read: usize, truncated: bool) -> Self {
        Self {
            bytes_read,
            truncated,
        }
    }

    /// Bytes written into the caller's buffer; `0` (with `!truncated`) signals
    /// orderly peer EOF.
    pub(crate) fn bytes_read(&self) -> usize {
        self.bytes_read
    }

    /// True if the received frame was larger than the caller's buffer.
    pub(crate) fn truncated(&self) -> bool {
        self.truncated
    }
}

/// Kernel-vouched peer credentials for an `AF_UNIX` connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cred {
    uid: u32,
    pid: Option<i32>,
}

impl Cred {
    pub(crate) fn new(uid: u32, pid: Option<i32>) -> Self {
        Self { uid, pid }
    }

    pub(crate) fn uid(&self) -> u32 {
        self.uid
    }

    pub(crate) fn pid(&self) -> Option<i32> {
        self.pid
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(feature = "force-stream")
))]
mod seqpacket {
    use std::io;
    use std::net::Shutdown;
    use std::path::Path;

    use tokio_seqpacket::{UnixSeqpacket, UnixSeqpacketListener};

    use super::{Cred, MessageInfo};

    pub(crate) struct SeqSocket(UnixSeqpacket);

    impl SeqSocket {
        pub(crate) async fn connect<P: AsRef<Path>>(address: P) -> io::Result<Self> {
            Ok(Self(UnixSeqpacket::connect(address).await?))
        }

        pub(crate) fn peer_cred(&self) -> io::Result<Cred> {
            let c = self.0.peer_cred()?;
            Ok(Cred::new(c.uid(), c.pid()))
        }

        pub(crate) async fn send(&self, data: &[u8]) -> io::Result<usize> {
            self.0.send(data).await
        }

        pub(crate) async fn recv(&self, buf: &mut [u8]) -> io::Result<MessageInfo> {
            let info = self.0.recv(buf).await?;
            Ok(MessageInfo::new(info.bytes_read(), info.truncated()))
        }

        pub(crate) fn shutdown(&self, how: Shutdown) -> io::Result<()> {
            self.0.shutdown(how)
        }
    }

    pub(crate) struct SeqListener(UnixSeqpacketListener);

    impl SeqListener {
        pub(crate) fn bind<P: AsRef<Path>>(address: P) -> io::Result<Self> {
            Ok(Self(UnixSeqpacketListener::bind(address)?))
        }

        pub(crate) async fn accept(&mut self) -> io::Result<SeqSocket> {
            Ok(SeqSocket(self.0.accept().await?))
        }
    }
}

#[cfg(any(
    test,
    not(all(
        any(target_os = "linux", target_os = "android"),
        not(feature = "force-stream")
    ))
))]
mod stream {
    use std::io;
    use std::net::Shutdown;
    use std::path::Path;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
    use tokio::net::{UnixListener, UnixStream};
    use tokio::sync::Mutex;

    use crate::codec::MAX_ENVELOPE_BYTES;

    use super::{Cred, MessageInfo};

    enum Phase {
        /// Reading the 4-byte big-endian length prefix (`hdr_have` bytes read so far).
        Header,
        /// Reading `stage.len()` payload bytes into the staging buffer (`filled` so far).
        Body,
        /// A legal-length frame (`1..=MAX_ENVELOPE_BYTES`) exceeded the caller's
        /// buffer: drain and discard `remaining` bytes without allocating `len`.
        Discard { remaining: usize },
    }

    struct Rd {
        half: OwnedReadHalf,
        phase: Phase,
        hdr: [u8; 4],
        hdr_have: usize,
        stage: Vec<u8>,
        filled: usize,
        scratch: Box<[u8; 8192]>,
        /// Set once framing is violated or an I/O error leaves stream boundaries
        /// untrustworthy; every subsequent `recv` fails immediately.
        dead: bool,
    }

    struct Wr {
        half: OwnedWriteHalf,
        /// True while a frame write is in flight. If a write fails or is
        /// cancelled mid-frame, the stream is poisoned and later sends fail.
        poisoned: bool,
    }

    /// Message-oriented local socket framed over `AF_UNIX SOCK_STREAM` using a
    /// 4-byte big-endian length prefix per frame.
    pub(crate) struct StreamSocket {
        rd: Mutex<Rd>,
        wr: Mutex<Wr>,
        cred: Option<Cred>,
        /// Cloned fd used only by `shutdown` so it can wake a blocked `recv`
        /// without acquiring `rd` or `wr`.
        ctl: std::os::unix::net::UnixStream,
    }

    impl StreamSocket {
        pub(super) fn from_stream(s: UnixStream) -> io::Result<Self> {
            let cred = s.peer_cred().ok().map(|c| Cred::new(c.uid(), c.pid()));
            let std = s.into_std()?;
            let ctl = std.try_clone()?;
            let (r, w) = UnixStream::from_std(std)?.into_split();
            Ok(Self {
                rd: Mutex::new(Rd {
                    half: r,
                    phase: Phase::Header,
                    hdr: [0; 4],
                    hdr_have: 0,
                    stage: Vec::new(),
                    filled: 0,
                    scratch: Box::new([0; 8192]),
                    dead: false,
                }),
                wr: Mutex::new(Wr {
                    half: w,
                    poisoned: false,
                }),
                cred,
                ctl,
            })
        }

        #[cfg_attr(
            all(
                any(target_os = "linux", target_os = "android"),
                not(feature = "force-stream")
            ),
            allow(dead_code)
        )]
        pub(crate) async fn connect<P: AsRef<Path>>(address: P) -> io::Result<Self> {
            Self::from_stream(UnixStream::connect(address).await?)
        }

        #[cfg(test)]
        pub(super) fn pair() -> io::Result<(Self, Self)> {
            let (a, b) = UnixStream::pair()?;
            Ok((Self::from_stream(a)?, Self::from_stream(b)?))
        }

        pub(crate) fn peer_cred(&self) -> io::Result<Cred> {
            self.cred
                .ok_or_else(|| io::Error::other("kernel did not report peer credentials"))
        }

        /// Send one length-prefixed frame. Serialized across tasks so frames
        /// never interleave.
        pub(crate) async fn send(&self, data: &[u8]) -> io::Result<usize> {
            if data.is_empty() || data.len() > MAX_ENVELOPE_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "frame length {} violates bounds (must be 1..={MAX_ENVELOPE_BYTES})",
                        data.len()
                    ),
                ));
            }
            let mut frame = Vec::with_capacity(4 + data.len());
            frame.extend_from_slice(&(data.len() as u32).to_be_bytes());
            frame.extend_from_slice(data);
            let mut w = self.wr.lock().await;
            if w.poisoned {
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "an earlier send did not finish; the stream is out of step",
                ));
            }
            w.poisoned = true;
            w.half.write_all(&frame).await?;
            w.poisoned = false;
            Ok(data.len())
        }

        /// Receive one frame into `buf`. Cancel-safe: dropping a pending `recv`
        /// future preserves partial header/body progress for the next call.
        ///
        /// Enforces `len == 0 || len > MAX_ENVELOPE_BYTES` **before** allocating
        /// a staging buffer, poisoning the stream and returning `InvalidData`.
        pub(crate) async fn recv(&self, buf: &mut [u8]) -> io::Result<MessageInfo> {
            let mut g = self.rd.lock().await;
            let st = &mut *g;
            if st.dead {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the stream is out of step",
                ));
            }
            loop {
                match st.phase {
                    Phase::Header => {
                        let n = rd(st.half.read(&mut st.hdr[st.hdr_have..]).await, &mut st.dead)?;
                        if n == 0 {
                            if st.hdr_have == 0 {
                                return Ok(MessageInfo::new(0, false));
                            }
                            st.dead = true;
                            return Err(io::Error::new(
                                io::ErrorKind::UnexpectedEof,
                                "peer closed in the middle of a length prefix",
                            ));
                        }
                        st.hdr_have += n;
                        if st.hdr_have < 4 {
                            continue;
                        }
                        st.hdr_have = 0;
                        let len = u32::from_be_bytes(st.hdr) as usize;
                        // Enforce frame length bounds BEFORE any allocation.
                        if len == 0 || len > MAX_ENVELOPE_BYTES {
                            st.dead = true;
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!(
                                    "frame length {len} violates bounds (must be 1..={MAX_ENVELOPE_BYTES})"
                                ),
                            ));
                        }
                        if len > buf.len() {
                            st.phase = Phase::Discard { remaining: len };
                        } else {
                            st.stage.clear();
                            st.stage.resize(len, 0);
                            st.filled = 0;
                            st.phase = Phase::Body;
                        }
                    }
                    Phase::Body => {
                        let n = rd(st.half.read(&mut st.stage[st.filled..]).await, &mut st.dead)?;
                        if n == 0 {
                            st.dead = true;
                            return Err(io::Error::new(
                                io::ErrorKind::UnexpectedEof,
                                "peer closed in the middle of a frame body",
                            ));
                        }
                        st.filled += n;
                        if st.filled < st.stage.len() {
                            continue;
                        }
                        st.phase = Phase::Header;
                        let len = st.stage.len();
                        let m = len.min(buf.len());
                        buf[..m].copy_from_slice(&st.stage[..m]);
                        st.stage = Vec::new();
                        return Ok(MessageInfo::new(m, len > buf.len()));
                    }
                    Phase::Discard { remaining } => {
                        let want = remaining.min(st.scratch.len());
                        let n = rd(st.half.read(&mut st.scratch[..want]).await, &mut st.dead)?;
                        if n == 0 {
                            st.dead = true;
                            return Err(io::Error::new(
                                io::ErrorKind::UnexpectedEof,
                                "peer closed in the middle of a truncated frame",
                            ));
                        }
                        if n < remaining {
                            st.phase = Phase::Discard {
                                remaining: remaining - n,
                            };
                        } else {
                            st.phase = Phase::Header;
                            // Blank caller's buffer so stale bytes from a previous
                            // frame cannot be mistaken for payload if a caller fails
                            // to check `truncated()`.
                            buf.fill(0);
                            return Ok(MessageInfo::new(buf.len(), true));
                        }
                    }
                }
            }
        }

        /// Shut down one or both halves without taking either lock, waking any
        /// task currently awaiting `recv`.
        pub(crate) fn shutdown(&self, how: Shutdown) -> io::Result<()> {
            self.ctl.shutdown(how)
        }
    }

    fn rd(r: io::Result<usize>, dead: &mut bool) -> io::Result<usize> {
        if r.is_err() {
            *dead = true;
        }
        r
    }

    #[cfg_attr(
        all(
            any(target_os = "linux", target_os = "android"),
            not(feature = "force-stream")
        ),
        allow(dead_code)
    )]
    pub(crate) struct StreamListener {
        inner: UnixListener,
    }

    #[cfg_attr(
        all(
            any(target_os = "linux", target_os = "android"),
            not(feature = "force-stream")
        ),
        allow(dead_code)
    )]
    impl StreamListener {
        pub(crate) fn bind<P: AsRef<Path>>(address: P) -> io::Result<Self> {
            Ok(Self {
                inner: UnixListener::bind(address)?,
            })
        }

        pub(crate) async fn accept(&mut self) -> io::Result<StreamSocket> {
            let (s, _) = self.inner.accept().await?;
            StreamSocket::from_stream(s)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::net::Shutdown;
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::io::AsyncWriteExt;
    use tokio::net::UnixStream;

    use crate::codec::MAX_ENVELOPE_BYTES;

    use super::stream::StreamSocket;

    #[tokio::test]
    async fn stream_round_trip_and_peer_cred() {
        let (a, b) = StreamSocket::pair().expect("pair");
        let cred = b.peer_cred().expect("peer_cred");
        // SAFETY: `getuid()`/`getpid()` are informational POSIX syscalls.
        assert_eq!(cred.uid(), unsafe { libc::getuid() });
        if let Some(pid) = cred.pid() {
            assert_eq!(pid, unsafe { libc::getpid() });
        }

        a.send(b"first").await.expect("send first");
        a.send(b"second-frame").await.expect("send second");

        let mut buf = [0u8; 64];
        let i1 = b.recv(&mut buf).await.expect("recv first");
        assert!(!i1.truncated());
        assert_eq!(&buf[..i1.bytes_read()], b"first");

        let i2 = b.recv(&mut buf).await.expect("recv second");
        assert!(!i2.truncated());
        assert_eq!(&buf[..i2.bytes_read()], b"second-frame");
    }

    #[tokio::test]
    async fn stream_rejects_zero_length_frame_and_poisons_reader() {
        let (mut raw_tx, raw_rx) = UnixStream::pair().expect("pair");
        let rx = StreamSocket::from_stream(raw_rx).expect("from_stream");

        raw_tx
            .write_all(&0u32.to_be_bytes())
            .await
            .expect("write zero len");

        let mut buf = [0u8; 64];
        let err = rx
            .recv(&mut buf)
            .await
            .expect_err("zero-length frame must fail");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);

        // Subsequent recv must remain dead.
        let err2 = rx
            .recv(&mut buf)
            .await
            .expect_err("dead stream must keep failing");
        assert_eq!(err2.kind(), io::ErrorKind::InvalidData);
    }

    #[tokio::test]
    async fn stream_rejects_oversize_frame_before_allocation() {
        // Test both MAX_ENVELOPE_BYTES + 1 and u32::MAX (4 GiB) with zero body
        // bytes sent — proves rejection happens strictly from the 4-byte header
        // before attempting any allocation or waiting for body bytes.
        for bad_len in [(MAX_ENVELOPE_BYTES + 1) as u32, u32::MAX] {
            let (mut raw_tx, raw_rx) = UnixStream::pair().expect("pair");
            let rx = StreamSocket::from_stream(raw_rx).expect("from_stream");

            raw_tx
                .write_all(&bad_len.to_be_bytes())
                .await
                .expect("write bad len");

            let mut buf = [0u8; 64];
            let err = tokio::time::timeout(Duration::from_secs(2), rx.recv(&mut buf))
                .await
                .expect("oversize header must fail immediately without waiting for body")
                .expect_err("oversize length must fail");
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[tokio::test]
    async fn stream_truncates_frame_larger_than_caller_buffer_and_blanks_buffer() {
        let (a, b) = StreamSocket::pair().expect("pair");

        a.send(b"0123456789").await.expect("send 10 bytes");
        a.send(b"next").await.expect("send next");

        let mut small = [0xAAu8; 4];
        let info = b.recv(&mut small).await.expect("recv truncated");
        assert!(info.truncated());
        assert_eq!(info.bytes_read(), small.len());
        assert_eq!(
            small, [0u8; 4],
            "truncated frame must blank caller buffer rather than leave stale bytes"
        );

        // Framing stayed synchronized: the following small frame reads intact.
        let mut ok_buf = [0u8; 16];
        let info2 = b.recv(&mut ok_buf).await.expect("recv next");
        assert!(!info2.truncated());
        assert_eq!(&ok_buf[..info2.bytes_read()], b"next");
    }

    #[tokio::test]
    async fn stream_recv_is_cancel_safe_across_header_and_body() {
        let (mut raw_tx, raw_rx) = UnixStream::pair().expect("pair");
        let rx = StreamSocket::from_stream(raw_rx).expect("from_stream");

        let payload = b"hello cancel-safe framing";
        let header = (payload.len() as u32).to_be_bytes();

        // Drip first 2 header bytes, then cancel recv via timeout.
        raw_tx.write_all(&header[..2]).await.expect("hdr part 1");
        let mut buf = [0u8; 64];
        assert!(
            tokio::time::timeout(Duration::from_millis(30), rx.recv(&mut buf))
                .await
                .is_err(),
            "recv must time out waiting for remaining header"
        );

        // Drip remaining 2 header bytes + first 5 body bytes, then cancel again.
        raw_tx.write_all(&header[2..]).await.expect("hdr part 2");
        raw_tx.write_all(&payload[..5]).await.expect("body part 1");
        assert!(
            tokio::time::timeout(Duration::from_millis(30), rx.recv(&mut buf))
                .await
                .is_err(),
            "recv must time out waiting for remaining body"
        );

        // Send rest of body; next recv must resume and deliver the complete payload.
        raw_tx.write_all(&payload[5..]).await.expect("body part 2");
        let info = tokio::time::timeout(Duration::from_secs(2), rx.recv(&mut buf))
            .await
            .expect("recv timed out")
            .expect("recv failed");
        assert!(!info.truncated());
        assert_eq!(&buf[..info.bytes_read()], payload);
    }

    #[tokio::test]
    async fn stream_mid_frame_eof_returns_unexpected_eof() {
        let (mut raw_tx, raw_rx) = UnixStream::pair().expect("pair");
        let rx = StreamSocket::from_stream(raw_rx).expect("from_stream");

        raw_tx.write_all(&10u32.to_be_bytes()).await.expect("hdr");
        raw_tx.write_all(b"abc").await.expect("partial body");
        drop(raw_tx);

        let mut buf = [0u8; 64];
        let err = rx.recv(&mut buf).await.expect_err("mid-body EOF must fail");
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[tokio::test]
    async fn stream_shutdown_wakes_blocked_recv_with_eof() {
        let (_a, b) = StreamSocket::pair().expect("pair");
        let b = Arc::new(b);
        let b_reader = Arc::clone(&b);
        let task = tokio::spawn(async move {
            let mut buf = [0u8; 64];
            b_reader.recv(&mut buf).await
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        b.shutdown(Shutdown::Both).expect("shutdown");

        let info = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("shutdown must wake blocked recv")
            .expect("reader panicked")
            .expect("clean EOF expected");
        assert_eq!(info.bytes_read(), 0);
        assert!(!info.truncated());
    }

    #[tokio::test]
    async fn stream_send_rejects_empty_and_oversize_inputs() {
        let (a, _b) = StreamSocket::pair().expect("pair");
        let err = a.send(&[]).await.expect_err("empty send must fail");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);

        let too_big = vec![1u8; MAX_ENVELOPE_BYTES + 1];
        let err = a.send(&too_big).await.expect_err("oversize send must fail");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[tokio::test]
    async fn stream_concurrent_sends_do_not_interleave() {
        let (a, b) = StreamSocket::pair().expect("pair");
        let a = Arc::new(a);

        let t1 = {
            let a = Arc::clone(&a);
            tokio::spawn(async move {
                let payload = vec![b'A'; 4096];
                for _ in 0..16 {
                    a.send(&payload).await.expect("send A");
                }
            })
        };
        let t2 = {
            let a = Arc::clone(&a);
            tokio::spawn(async move {
                let payload = vec![b'B'; 4096];
                for _ in 0..16 {
                    a.send(&payload).await.expect("send B");
                }
            })
        };

        let mut buf = vec![0u8; 8192];
        let mut count_a = 0usize;
        let mut count_b = 0usize;
        for _ in 0..32 {
            let info = b.recv(&mut buf).await.expect("recv");
            assert!(!info.truncated());
            assert_eq!(info.bytes_read(), 4096);
            let slice = &buf[..info.bytes_read()];
            if slice.iter().all(|&byte| byte == b'A') {
                count_a += 1;
            } else if slice.iter().all(|&byte| byte == b'B') {
                count_b += 1;
            } else {
                panic!("frames interleaved across concurrent senders");
            }
        }
        t1.await.expect("t1");
        t2.await.expect("t2");
        assert_eq!(count_a, 16);
        assert_eq!(count_b, 16);
    }
}
