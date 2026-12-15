# Security policy

## Reporting a vulnerability

**Do not open a public issue for a vulnerability.** Report it privately, by either of these:

1. **GitHub private vulnerability reporting:** use the "Report a vulnerability" button on the [Security tab of this repository](https://github.com/slash-builder/message-kit/security/advisories/new). Only the maintainer and you see the report.
2. **Email:** security@slashbuilder.com, for when GitHub's form is not an option for you.

Please include:

* what you found and where (file, function or page);
* the commit of `main` you looked at (`git rev-parse HEAD`) and your operating system;
* steps to reproduce it, or a short proof of concept;
* what you think the impact is, and whether anyone else knows.

## What to expect

You get an **acknowledgement within 7 days**, from a person. Nothing else is promised: this project has one maintainer, no paid support and no fixed fix time. If the report is valid, the reply says what happens next; if it is not, it says why.

## Supported versions

This project is pre-1.0. **Only the latest release and the latest commit of `main` are supported.** Older versions get no fixes; update to the latest release.

## Scope

In scope: the code and the documentation in **this repository**: the Rust crate, including the envelope codec, the router, the capability gate for off-machine delivery and the local bus (for example a frame that crashes the decoder, bypasses the size limit, or reaches a handler it should not).

Out of scope: the wire schema itself (it is owned by [`slash-builder/hearth`](https://github.com/slash-builder/hearth); report a schema problem there), any remote-transport implementation that uses this crate, and third-party services and software (GitHub, Rust and its packages). A problem there belongs with its owners. If you are not sure where something belongs, report it here, privately.
