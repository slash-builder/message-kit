// Centralized, pinned Rust toolchain image — bump here to move every stage at once.
// Build, test, and publish run inside this container so the Rust version stays
// decoupled from the Jenkins agent host. Pinned to latest stable as of 2026-06.
def RUST_IMAGE = 'rust:1.94'

pipeline {
  // Pin to the Docker-capable Linux build host. `agent any` can land on
  // a node with no `docker` CLI at all (confirmed live 2026-08-26 across
  // several kit repos: the first real CI run failed with "docker: not
  // found" before any `docker { image ... }` stage agent ever got a
  // chance to run) -- same fix already applied in quickring/gateway,
  // quickring/hub, and slash-builder/substrate-kit's own Jenkinsfiles
  // for the identical reason.
  agent { label 'linux-build' }

  environment {
    NEXUS_URL  = 'https://nexus.softsurve.com'
    // RELATIVE on purpose -- do not restore `"${WORKSPACE}/.cargo"`.
    //
    // `${WORKSPACE}` here is interpolated once, against the *top-level*
    // agent's workspace. The docker stages below bind-mount only their OWN
    // workspace, and when a second build runs concurrently on the same node
    // Jenkins hands that stage `...<job>@2` instead. The absolute path then
    // named a directory that is not mounted into the container and does not
    // exist on the host at all, so cargo died with:
    //
    //   error: failed to create directory `.../<job>/.cargo/registry/cache/...`
    //   Caused by: Read-only file system (os error 30)
    //
    // Confirmed live 2026-09-12 on PR-14 builds 3 and 4: the container ran
    // with `-w .../PR-14@2 -v .../PR-14@2:...:rw`, while the error path was
    // the non-`@2` sibling, and `ls` on europa showed only `@2` existed.
    // `main` builds were unaffected because nothing forced a second
    // workspace -- which is exactly why this read as intermittent.
    //
    // Cargo resolves a relative CARGO_HOME against the cwd (verified), and
    // every `sh` step in this file runs in the stage's workspace with no
    // `cd`, so `.cargo` is always that stage's own workspace on every agent
    // -- Linux, `@2`, win32, and macOS alike.
    CARGO_HOME = '.cargo'
  }

  stages {

    stage('Pre-flight') {
      steps {
        script {
          def msg = sh(script: 'git log -1 --pretty=%B', returnStdout: true).trim()
          if (msg.contains('[skip ci]')) {
            currentBuild.result = 'NOT_BUILT'
            error('Commit contains [skip ci] — aborting.')
          }
        }
      }
    }

    stage('Build & Test') {
      // Cross-platform matrix (2026-08-29). Each branch is an independent
      // agent + checkout — see the per-branch comments for exactly what is
      // proven versus a known, documented gap.
      //
      // AF_UNIX SOCK_SEQPACKET portability (read before touching this):
      // this crate's local transport (src/router.rs, behind the FROZEN
      // Router::register / Router::dial_local surface — see src/lib.rs's
      // "v0.1 frozen surface" module doc) is built on `tokio-seqpacket`,
      // which is Linux-only. Verified directly against this pipeline's own
      // rust:1.94 image, not assumed:
      //   - x86_64-pc-windows-gnu: hard COMPILE failure — `filedesc` (a
      //     transitive dep of tokio-seqpacket) is gated with
      //     compile_error!("This crate only supports Unix platforms.").
      //   - aarch64-apple-darwin: hard COMPILE failure inside
      //     tokio-seqpacket 0.9.1 itself (src/ucred.rs) — its macOS
      //     getpeereid/c_void FFI path doesn't resolve on that target.
      //     Not a semantic SOCK_SEQPACKET gap, a bug in the crate's own
      //     macOS cfg arm.
      // Neither is a test failure or a hang — both are cargo-build-time
      // errors. A real fix means a feature-gated local-transport seam
      // split out of the FROZEN Router surface — a messaging-architect
      // design call, not a CI change, so it is deliberately NOT attempted
      // here. The windows/macos-arm64 branches below still run the real
      // `cargo build` + `cargo test` for visibility, wrapped in
      // catchError(buildResult: 'UNSTABLE') so this known, already-
      // diagnosed failure shows up UNSTABLE in build history instead of
      // either blocking Publish or being silently skipped.
      parallel {

        stage('Linux') {
          // One parallel branch holding ONE linux-build executor; its two legs run in sequence on it.
          stages {
            stage('linux-amd64') {
              // Unchanged from the pre-matrix single-leg pipeline: real
              // fmt/clippy/test/build against the pinned Rust image, on the
              // Docker-capable linux-build host. Publish depends on this leg.
              // Runs as root: this kit apt-installs protobuf-compiler at build time.
              // chown the workspace back to the Jenkins UID at the end so post→cleanWs() can delete it.
              agent { docker { image RUST_IMAGE; args '-u root'; reuseNode true } }
              steps {
                sh '''
                  apt-get update -qq && apt-get install -y -qq protobuf-compiler
                  # Vendored-schema drift gate (ADR-0002): message-kit vendors a
                  # PINNED copy of the canonical quickring.v1 schema and does not
                  # own it. Runs before cargo so a hand-edited .proto fails with an
                  # explanation instead of silently changing generated types.
                  sh scripts/check-vendored-proto.sh
                  rustup component add rustfmt clippy
                  cargo fmt --check
                  cargo clippy --all-targets -- -D warnings
                  cargo test
                  # CLUS-163: the wire layer must stand without the local-bus
                  # runtime (default-features = false), and its dependency tree
                  # must stay free of tokio / tokio-seqpacket / async-trait / libc.
                  sh scripts/check-wire-only.sh
                  cargo clippy --no-default-features --all-targets -- -D warnings
                  cargo test --no-default-features
                  cargo build --release
                '''
              }
              post {
                always { sh 'chown -R "$(stat -c "%u:%g" "$WORKSPACE/.git")" "$WORKSPACE" 2>/dev/null || true' }
              }
            }

            stage('linux-arm64-cross') {
              // No native Linux arm64 agent exists yet. Cross-compile on the
              // amd64 linux-build host instead, via the aarch64-unknown-linux-gnu
              // target + a cross-linker (gcc-aarch64-linux-gnu) — a real arm64
              // artifact, produced today, without a dedicated agent. No AF_UNIX
              // portability problem here: the target OS is still Linux, so
              // tokio-seqpacket's Unix-only code path is unaffected. Build-only
              // by design, not a shortcut — running the resulting arm64 binary
              // would need qemu-user emulation, which this agent doesn't have
              // set up, so `cargo test` is intentionally not attempted here.
              // Runs AFTER the amd64 leg, on the same linux-build node and workspace (reuseNode),
              // instead of in parallel on a second allocation. The old shape held one linux-build
              // executor and asked for another, so enough concurrent builds could each hold one and
              // wait for a second with none free (SOF-57: four builds stuck 190 minutes, 39 queued).
              // Sequential removes the second request. It builds into its own CARGO_TARGET_DIR, and
              // because this container runs as root it hands file ownership back afterwards: root-owned
              // files in a shared target/ blocked the non-root amd64 leg when the two ran in PARALLEL
              // on one workspace (confirmed on device-kit), which is why they must not overlap.
              agent { docker { image RUST_IMAGE; args '-u root'; reuseNode true } }
              environment { CARGO_TARGET_DIR = 'target-aarch64' }
              steps {
                sh '''
                  apt-get update -qq && apt-get install -y -qq protobuf-compiler gcc-aarch64-linux-gnu
                  sh scripts/check-vendored-proto.sh
                  rustup target add aarch64-unknown-linux-gnu
                  export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
                  cargo build --release --target aarch64-unknown-linux-gnu
                '''
              }
              // post runs inside the same root container, on success AND failure. Remove the arm64 build dir
              // first: this workspace is shared with the Publish stage, and `cargo publish --allow-dirty` would
              // package an untracked target-aarch64/ (Cargo.toml `exclude` is the second line of defence).
              // Then hand ownership back so post->cleanWs() can delete the workspace.
              post {
                always {
                  sh '''
                    rm -rf "$WORKSPACE/target-aarch64" || true
                    chown -R "$(stat -c "%u:%g" "$WORKSPACE/.git")" "$WORKSPACE" 2>/dev/null || true
                  '''
                }
              }
            }
          }
        }

        stage('windows') {
          // See the AF_UNIX portability note above `parallel`: confirmed
          // compile-time failure (filedesc refuses to build off Unix), not
          // a flaky or unproven leg. catchError keeps a real, expected,
          // already-diagnosed failure from blocking Publish while still
          // surfacing it (UNSTABLE) instead of hiding behind a skip.
          //
          // skipDefaultCheckout + an explicit `checkout scm` INSIDE
          // catchError, not the implicit pre-steps checkout Declarative
          // Pipeline normally does for a stage-level `agent`: that implicit
          // checkout runs before `steps` even starts, so it is NOT shielded
          // by a catchError placed inside `steps`, and its failure would be
          // an uncaught exception that fails this whole parallel branch
          // (and could abort the stage / block Publish on main) instead of
          // landing as an isolated UNSTABLE leg. Confirmed live: PR #11's
          // build #1 hit exactly this — the win32 agent's checkout failed
          // on a GitHub PAT rejection ("Password authentication is not
          // supported"), a credential issue on that agent, unrelated to
          // this repo's code, and outside this change's scope to fix.
          agent { label 'win32' }
          options { skipDefaultCheckout() }
          steps {
            catchError(buildResult: 'UNSTABLE', stageResult: 'FAILURE') {
              checkout scm
              bat '''
                cargo build
                cargo test
              '''
            }
          }
        }

        stage('macos-arm64') {
          // See the AF_UNIX portability note above `parallel`: confirmed
          // compile-time failure inside tokio-seqpacket 0.9.1's own macOS
          // ucred.rs, not a flaky or unproven leg. Same catchError
          // treatment as windows, for the same reason, including wrapping
          // the checkout (see the windows branch's comment for why) — also
          // confirmed live: PR #11's build #1 hit a *different* saturn
          // issue first, `cargo: command not found` (no Rust toolchain on
          // that agent's PATH), which is exactly the kind of leg-local
          // failure this stage is built to surface without blocking
          // Publish.
          //
          // `saturn` also has a documented history of going offline
          // outright (confirmed live again 2026-09-05: PR #12's builds #1
          // both showed "'saturn' is offline" and this stage never got an
          // executor at all). Cancelling the stuck queue item is the known
          // manual unblock, but it isn't a fix — the next push wedges the
          // same way, and every future build (this repo and others sharing
          // this pattern) hangs until someone notices and cancels by hand.
          //
          // A first attempt at this fix put `timeout` in the stage-level
          // `options {}` block, matching `slash-builder/spec-kit`'s
          // Jenkinsfile — that DOES bound the hang (confirmed live: build
          // #2 sat waiting for `saturn` and was force-cut at exactly the
          // 30-minute mark), but it does NOT land as UNSTABLE the way
          // catchError intends. A stage-`options` timeout wraps the node
          // allocation itself, which happens *before* `steps` (and thus
          // before catchError, which only wraps `steps`' own content) ever
          // starts — the exact same "not shielded by a catchError placed
          // inside steps" gap already documented on the `windows` branch
          // above for implicit checkout, just tripped here by node
          // allocation instead. Confirmed live: build #2 still finished
          // ABORTED, not UNSTABLE, once the timeout fired.
          //
          // Real fix: `agent none` here, with `timeout` and the manual
          // `node('saturn') { ... }` allocation moved *inside* `steps`,
          // nested inside catchError — so catchError's try/catch genuinely
          // covers the whole risky span (node allocation included), not
          // just the shell commands that only run after a node was already
          // granted. A real macOS failure once `saturn` is healthy again
          // still surfaces as UNSTABLE via the same catchError, unchanged.
          agent none
          steps {
            catchError(buildResult: 'UNSTABLE', stageResult: 'FAILURE') {
              timeout(time: 30, unit: 'MINUTES') {
                node('saturn') {
                  checkout scm
                  sh '''
                    cargo build
                    cargo test
                  '''
                }
              }
            }
          }
        }

      }
    }

    stage('Publish') {
      when { branch 'main' }
      // Root for the protobuf-compiler apt-install; workspace ownership restored in post.
      agent { docker { image RUST_IMAGE; args '-u root'; reuseNode true } }
      steps {
        withCredentials([
          usernamePassword(
            credentialsId: 'nexus-credentials',
            usernameVariable: 'NEXUS_USER',
            passwordVariable: 'NEXUS_PASS'
          ),
          usernamePassword(
            credentialsId: 'github-token',
            usernameVariable: 'GIT_USER',
            passwordVariable: 'GIT_TOKEN'
          )
        ]) {
          sh '''
            apt-get update -qq && apt-get install -y -qq protobuf-compiler
            git config --global --add safe.directory "$WORKSPACE"
            git config --global user.email "ci@softsurve.com"
            git config --global user.name  "Sol CI"

            set -eu

            origin=$(git config --get remote.origin.url)
            path=$(printf '%s' "$origin" | sed -E 's#(git@github.com:|https://github.com/)##; s#[.]git$##')
            remote="https://${GIT_USER}:${GIT_TOKEN}@github.com/${path}.git"

            # Tags are the version source of truth — bump the patch above the latest vX.Y.Z.
            git fetch --tags --quiet "$remote" || true
            latest=$(git tag -l 'v*.*.*' | sort -V | tail -1)
            if [ -z "$latest" ]; then
              next="0.1.0"
            else
              v=${latest#v}; maj=${v%%.*}; rest=${v#*.}; min=${rest%%.*}; pat=${rest##*.}
              next="${maj}.${min}.$((pat + 1))"
            fi
            echo "Publishing ${path} v${next}"

            # Set the crate version for this publish (ephemeral; tags stay the source of truth).
            if [ -f Cargo.toml ]; then
              sed -i 's/^version = ".*"/version = "'"$next"'"/' Cargo.toml
            fi

            # Cargo registry auth.
            #
            # Only append [registries.lockamy] here if this repo does not
            # ALSO git-track it in .cargo/config.toml (the pattern a repo
            # needs the moment it *consumes* another lockamy-registry crate,
            # not just publishes one -- see CLUS-62). If it ever gains that
            # tracked file, re-appending the same key here duplicates it and
            # cargo publish fails with a TOML parse error before reaching
            # Nexus. Same bug found and fixed identically in identity-kit,
            # storage-kit, and fabric-kit, 2026-08-29 -- fixed here
            # proactively before this repo hits it too.
            mkdir -p "$CARGO_HOME"
            if [ -f .cargo/config.toml ] && grep -qF '[registries.lockamy]' .cargo/config.toml; then
              cat >> "$CARGO_HOME/config.toml" <<EOF

[registries.lockamy-hosted]
index = "sparse+${NEXUS_URL}/repository/cargo-hosted/"

[registry]
default = "lockamy"
EOF
            else
              cat >> "$CARGO_HOME/config.toml" <<EOF
[registries.lockamy]
index = "sparse+${NEXUS_URL}/repository/cargo-group/"

[registries.lockamy-hosted]
index = "sparse+${NEXUS_URL}/repository/cargo-hosted/"

[registry]
default = "lockamy"
EOF
            fi
            # Nexus speaks HTTP Basic; cargo sends the token verbatim as the Authorization header,
            # so the token must be "Basic <base64(user:pass)>" — not a bare user:pass.
            BASIC="Basic $(printf '%s:%s' "${NEXUS_USER}" "${NEXUS_PASS}" | base64 -w0)"
            printf '[registries.lockamy]\ntoken = "%s"\n[registries.lockamy-hosted]\ntoken = "%s"\n' \
              "${BASIC}" "${BASIC}" >> "$CARGO_HOME/credentials.toml"
            chmod 0600 "$CARGO_HOME/credentials.toml"

            # Publish (allow-dirty: the version was just set in-tree).
            # Idempotent: a version already present on Nexus is treated as success,
            # so re-running a build that already published doesn't fail the pipeline.
            set +e
            pub_out=$(cargo publish --registry lockamy-hosted --allow-dirty 2>&1)   # resolve via group (default), publish to hosted
            pub_rc=$?
            set -e
            printf '%s\n' "$pub_out"
            if [ "$pub_rc" -ne 0 ]; then
              if printf '%s' "$pub_out" | grep -qiE 'already (exists|uploaded)|already been uploaded|version .* is already'; then
                echo "v${next} already published — treating as success (idempotent)."
              else
                exit "$pub_rc"
              fi
            fi

            # Record the release as a tag and push it back to origin (skip if it already exists).
            if git rev-parse -q --verify "refs/tags/v${next}" >/dev/null; then
              echo "Tag v${next} already exists locally — skipping tag."
            else
              git tag "v${next}"
              git push "$remote" "v${next}" || echo "Tag push skipped (already on origin)."
            fi
          '''
        }
      }
      post {
        always { sh 'chown -R "$(stat -c "%u:%g" "$WORKSPACE/.git")" "$WORKSPACE" 2>/dev/null || true' }
      }
    }

  }
  post {
    success { echo 'message-kit pipeline succeeded' }
    failure { echo 'Pipeline failed.' }
    always  { cleanWs() }
  }
}
