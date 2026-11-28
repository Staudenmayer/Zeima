// Weekly dependency audit: .github/workflows/audit.yml on Jenkins (docs/jenkins.md). "Build Now" = workflow_dispatch.
pipeline {
  agent { label 'zeima-linux' }

  triggers {
    // Every Monday, 05:17 UTC.
    cron('TZ=Etc/UTC\n17 5 * * 1')
  }

  options {
    skipDefaultCheckout()
    disableConcurrentBuilds()
    timeout(time: 1, unit: 'HOURS')
    timestamps()
    buildDiscarder(logRotator(numToKeepStr: '30'))
  }

  environment {
    CI = 'true'
    RUSTUP_TOOLCHAIN = 'stable'
  }

  stages {
    stage('audit') {
      steps {
        checkout scm
        sh 'git reset --hard -q && git clean -xdff -q -e target/'
        sh 'bash ci/jenkins/tools.sh bun rust cargo-audit'
        sh 'bun install --frozen-lockfile'
        sh 'bun audit --audit-level=high'
        sh 'cargo audit'
      }
    }
  }
}
