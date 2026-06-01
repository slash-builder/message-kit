// Centralized, pinned Rust toolchain image — bump here to move every stage at once.
// Build, test, and publish run inside this container so the Rust version stays
// decoupled from the Jenkins agent host. Pinned to latest stable as of 2026-06.
def RUST_IMAGE = 'rust:1.94'

pipeline {
  agent any

  environment {
    NEXUS_URL  = 'https://nexus.softsurve.com'
    CARGO_HOME = "${WORKSPACE}/.cargo"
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
      // Runs as root: this kit apt-installs protobuf-compiler at build time.
      // chown the workspace back to the Jenkins UID at the end so post→cleanWs() can delete it.
      agent { docker { image RUST_IMAGE; args '-u root'; reuseNode true } }
      steps {
        sh '''
          apt-get update -qq && apt-get install -y -qq protobuf-compiler
          rustup component add rustfmt clippy
          cargo fmt --check
          cargo clippy --all-targets -- -D warnings
          cargo test
          cargo build --release
        '''
      }
      post {
        always { sh 'chown -R "$(stat -c "%u:%g" "$WORKSPACE/.git")" "$WORKSPACE" 2>/dev/null || true' }
      }
    }

    stage('Publish') {
      when { buildingTag() }
      // Root for the protobuf-compiler apt-install; workspace ownership restored in post.
      agent { docker { image RUST_IMAGE; args '-u root'; reuseNode true } }
      steps {
        withCredentials([usernamePassword(
          credentialsId: 'nexus-credentials',
          usernameVariable: 'NEXUS_USER',
          passwordVariable: 'NEXUS_PASS'
        )]) {
          sh '''
            apt-get update -qq && apt-get install -y -qq protobuf-compiler
            mkdir -p "$CARGO_HOME"
            cat >> "$CARGO_HOME/config.toml" <<EOF
[registries.lockamy]
index = "${NEXUS_URL}/repository/cargo-hosted/"

[registry]
default = "lockamy"
EOF
            printf '[registries.lockamy]\ntoken = "%s:%s"\n' \
              "${NEXUS_USER}" "${NEXUS_PASS}" >> "$CARGO_HOME/credentials.toml"
            chmod 0600 "$CARGO_HOME/credentials.toml"

            cargo publish --registry lockamy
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
