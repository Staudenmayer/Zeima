# Jenkins

The Jenkins equivalent of the GitHub workflows (which stay as they are):

| File | Replaces | Job type |
|---|---|---|
| `Jenkinsfile` | `.github/workflows/ci.yml` | multibranch: `main` and pull requests |
| `ci/jenkins/release.Jenkinsfile` | `release.yml` | multibranch: tags only |
| `ci/jenkins/audit.Jenkinsfile` | `audit.yml` | pipeline from SCM, branch `main` |

Shell logic is in `ci/jenkins/*.sh`; asset naming and `latest.json` in `scripts/release-assets.mjs`
(`node --test scripts/release-assets.test.mjs scripts/release-finalize.test.mjs`). A change to a workflow has to be repeated here.

If GitHub Actions starts working again, disable the workflows in the repository's Actions settings first: a tag would
otherwise be released twice.

## Security model

- Pull request code runs with Docker access, which is root on the agent. **Never build fork pull requests**: do not add
  the "Discover pull requests from forks" behaviour.
- Release credentials live **only in the release folder's** credential store. A pull request can edit the `Jenkinsfile`
  and read any credential its job can see, so the global store and the CI folder must hold nothing that publishes or signs.
- **The release agents must run on a separate VM or host from the CI agents**: no shared Docker daemon, operating system
  user or `HOME`. Why: membership in the `docker` group is root on that machine, so any CI build can read or change
  everything on it, including a running release's secrets and the agent itself. Even without Docker, a shared user lets
  a CI build poison what a later release executes or links in: `~/.cargo` (registry sources, installed binaries such as
  `cargo-audit` or `wasm-bindgen`), `~/.rustup` (the compiler), bun's cache, `~/.m2`, `~/.cache/tauri` (bundling tools),
  shell start files. Separate labels or a second agent process on the same system do **not** protect against this.
- With only one physical machine, run CI and release in **separate VMs** (each with its own Docker daemon and disk).
  Running both on one operating system is a real risk: whoever can get code into a CI build (any branch or pull request
  author, or a compromised dependency) can then obtain the signing keys and the release token. A hypervisor escape or a
  compromised VM host remains possible with VMs.
- Restrict the release agents to the release folder (Job Restrictions plugin, or Folders Plus): a pull request's
  `Jenkinsfile` can name any agent label. Do not run builds on the controller.
- Only trusted people get permission to configure, build or replay release jobs, and to push `v*` tags: a tag runs the
  tagged code with the signing keys (as on GitHub). Add a GitHub **tag ruleset** for `v*` that restricts creating,
  updating and deleting such tags to the release maintainers.

### Residual risks

- The updater signing key (and, on macOS, the Apple values) are environment variables of `tauri build`, so every build
  script, proc macro, Vite plugin and `beforeBuildCommand` of every dependency can read them. This is the same as in
  `release.yml`; lockfiles and the dependency audit reduce the risk but do not remove it.
- Release agents are persistent: the checkout is cleaned, but `~/.cargo`, rustup, bun and Tauri caches carry over from
  one release to the next. Fresh (ephemeral) agents avoid that; GitHub's runners are fresh each time.
- Tools are taken from the agent or downloaded at build time (latest stable Rust, `cargo-audit`, bun, container tags),
  not pinned by digest. Keeping the agents patched is your job.
- Jenkins masks secrets in logs only as exact text; a build that transforms a secret can still print it. Limit who can
  read release logs. The controller and its administrators can read all credentials.
- A pull request's `Jenkinsfile` can bind the SCM credential (`zeima-github-scm`, Commit statuses write) and mark its
  own commit green, which defeats required status checks and `scripts/release.sh --jenkins`. Accept this and review
  `Jenkinsfile` changes, or use a GitHub App and require the check from that app as its source. The latter only helps if
  pull request code cannot bind a credential that posts as that app.
- CI on `main` shares `~/.cargo/bin` (`cargo-audit`, `wasm-bindgen`) and the rustup toolchains with pull request builds
  on the same agent, so a pull request can poison later audit results and commit statuses of `main`, including the
  weekly audit. This is acceptable only if fork pull requests are never built.

## Agents

| Label | Used by |
|---|---|
| `zeima-linux` | CI, audit |
| `zeima-windows`, `zeima-macos` | CI, only if selected |
| `zeima-release-linux` | release: verify, create, Linux build, publish, add-ons |
| `zeima-release-windows`, `zeima-release-macos` | release, only if selected |

Tools must be on the agent's `PATH` (set it in the node's environment, including `~/.cargo/bin` and bun's folder).

### Linux agent

**Ubuntu 22.04 x86_64**, the agent running directly on the host or VM (not inside a container: the builds reach
containers on `127.0.0.1` and bind-mount the workspace). Release builds fail on a glibc newer than 2.35, because the
AppImage, deb and rpm would not run on older systems.

```sh
sudo apt-get install -y build-essential pkg-config curl wget file git zip unzip jq python3 libssl-dev libdbus-1-dev \
  libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev patchelf xdg-utils libfuse2
echo '127.0.0.1 id.localhost' | sudo tee -a /etc/hosts     # self-hosted smoke test
```

Also, from their vendors' repositories or installers:

- Node **24**, bun (1.4.x; the workflows take the latest), rustup (the build installs the latest stable toolchain)
- JDK **21** (Temurin) with `JAVA_HOME` set, Maven 3.9
- Docker Engine with the compose v2 plugin; the agent user is in the `docker` group
- GitHub CLI `gh`, **a recent version**, on the release agent: it has to find draft releases by their tag and support
  `gh release edit --latest`
- a Java version that your Jenkins release supports, to run the agent itself

`wasm-bindgen` **0.2.100** and the latest `cargo-audit` are installed by `ci/jenkins/tools.sh` on first use.
PostgreSQL **17** and `oasdiff` **v1.11.0** run as containers.

The smoke test needs the `/etc/hosts` line above. `CONTAINER_NETWORK` (the network `deploy/keycloak/apply.sh` joins) is
set by `ci/jenkins/selfhosted.sh` to `<compose project>_default`; do not set it globally.

Builds on one machine do not clash: each has its own compose project, volumes, image tags and Docker-chosen loopback
ports (`ci/jenkins/compose.jenkins.yml` replaces `deploy/compose.ci.yml`). Containers are removed after each build, also
on failure or abort. If an agent dies mid-build, remove leftovers named `zeima-ci-*` by hand. CI runs up to six Linux
stages at once; give the agent as many executors as its memory allows (fewer only means queueing).

### Windows and macOS agents

- Windows x64: Git, rustup, Visual Studio Build Tools (C++), WebView2; for releases also Node 24 and bun.
- macOS (Apple silicon): Xcode command line tools, rustup; for releases also Node 24 and bun.

## Plugins

Pipeline (`workflow-aggregator`), Pipeline: Declarative, Git, GitHub Branch Source, Credentials Binding, Plain
Credentials, Folders, Timestamper, Basic Branch Build Strategies (tag builds), Job Restrictions (release agents).

## Environment variables

*Manage Jenkins → System → Global properties*. They replace the repository variables.

| Name | Meaning |
|---|---|
| `ZEIMA_CI_PLATFORMS` | CI platforms, comma separated; default `linux`, which must be included |
| `ZEIMA_RELEASE_PLATFORMS` | default release platforms; default `linux` |
| `ZEIMA_ENTITLEMENT_KEYS` | licence issuer public keys compiled into releases |
| `ZEIMA_ADDON_VENDOR_KEYS` | addon publisher public keys; required for a final release |
| `ZEIMA_ALLOW_RELEASE_WITHOUT_ADDON_KEY` | `true` allows a final release without them |
| `ZEIMA_ALLOW_UNSIGNED_MACOS` | `true` allows an unsigned final macOS release |
| `ZEIMA_PLATFORM_TIMEOUT_MINUTES` | release: limit per platform, including the wait for an agent; default `120` |
| `ZEIMA_GITHUB_REPO` | default `Staudenmayer/zeima` |

Set `ZEIMA_CI_PLATFORMS=linux,windows,macos` and `ZEIMA_RELEASE_PLATFORMS=linux,windows,macos` once all agents exist.
Platforms left out are reported: the build description says so and a "Skipped platforms" stage turns yellow. A CI build
stays successful; a release build ends **unstable**.

## Credentials

Create two folders, for example `zeima-ci` (CI and audit jobs) and `zeima-release`.

| ID | Where | Type | Content |
|---|---|---|---|
| `zeima-github-scm` | both folders | username + token, or GitHub App | checkout, scanning, commit status |
| `zeima-github-release-token` | release | secret text | creates releases and uploads assets |
| `zeima-tauri-signing-key` | release | secret text | `TAURI_SIGNING_PRIVATE_KEY` |
| `zeima-tauri-signing-key-password` | release | secret text | only if the key has a password |
| `zeima-apple-certificate` | release | secret text | `.p12`, base64 |
| `zeima-apple-certificate-password` | release | secret text | |
| `zeima-apple-signing-identity` | release | secret text | |
| `zeima-apple-id` | release | secret text | |
| `zeima-apple-password` | release | secret text | app-specific password |
| `zeima-apple-team-id` | release | secret text | |

Leave unused optional credentials out. Without the certificate the macOS build is unsigned and the other `zeima-apple-*`
values are ignored.

Fine-grained tokens, limited to this repository:

- SCM: Contents read, Pull requests read, Commit statuses read and write (Metadata read is automatic). Webhooks read and
  write only if Jenkins is to create the hook itself.
- Release: Contents read and write, nothing else.

## Jobs

**CI** (`zeima-ci` folder): Multibranch Pipeline, GitHub source with `zeima-github-scm`, script path `Jenkinsfile`.

- Discover branches (all), and "Filter by name (with regular expression)": `main|PR-\d+`
- Discover pull requests from origin: *merging the pull request with the current target branch revision*
- no fork discovery
- Advanced "Specify ref specs": `+refs/heads/*:refs/remotes/@{remote}/*` (the breaking API change check compares with
  `origin/<target branch>` and fails if it was not fetched)

A newer build of the same branch or pull request aborts the running one.

**Release** (`zeima-release` folder): Multibranch Pipeline, script path `ci/jenkins/release.Jenkinsfile`.

- Behaviours: **only** "Discover tags", plus the name filter `v\d+\.\d+\.\d+.*`
- Build strategies: "Tags", and **ignore tags older than 1 day** so that the first scan does not rebuild old releases
- The pipeline itself also refuses anything but a semver tag.
- The age of a lightweight tag is that of its commit, so one put on a commit older than a day is **skipped without any
  message**. Use annotated tags (`git tag -a`, as `scripts/release.sh` does), or start the tag's job by hand.

**Audit** (`zeima-ci` folder): Pipeline from SCM, branch `main`, script path `ci/jenkins/audit.Jenkinsfile`. Run it once
by hand to register the schedule (Mondays 05:17 UTC). Add a notification of your choice for failures; Jenkins sends
none by default.

## Triggers and status

- **Webhook** (Jenkins reachable from GitHub): add `https://<jenkins>/github-webhook/` with the push and pull request
  events. Tag pushes are push events.
- **Polling** (not reachable): in both multibranch jobs enable "Scan Multibranch Pipeline Triggers → Periodically if not
  otherwise run", for example every 5 minutes. This needs outbound access only.

GitHub Branch Source reports a commit status (`continuous-integration/jenkins/pr-merge` for pull requests,
`.../branch` for `main`) with the SCM credential. It is one status for the whole build, not one per job, and it is green
even when Windows or macOS were not selected. Set *Jenkins URL* so that its link works.

## Releasing

```sh
scripts/release.sh 1.2.3 --jenkins
```

`--jenkins` requires the commit status `continuous-integration/jenkins/branch` of the commit to be `success` (read with
`gh api`; a missing status or a `gh` that is not logged in stops the release) and does not look for GitHub secrets or
variables, so a missing Jenkins credential only shows up in the release job. `--watch` is not available with it. It is a
guard against mistakes, not a security control: anyone can leave it out or push a tag directly, and the status can be
forged (see "Residual risks"). `gh` takes the repository for this query from the checkout's default repository; with
several remotes or a fork, check it with `gh repo set-default --view`. Without
`--jenkins` the script behaves as before. By hand: `node scripts/version.mjs set 1.2.3`, commit,
`git tag v1.2.3 && git push origin main v1.2.3`. See [releasing.md](releasing.md) for keys.

The release job then verifies, creates the GitHub release, builds the selected platforms side by side, uploads all
installers in one stage, writes `latest.json` once, and attaches the six add-ons if every selected platform succeeded.

### When a release becomes "latest"

Apps read `releases/latest/download/latest.json`, so:

- A final release is created as a **draft**. It is published, and marked latest, only after `latest.json` is uploaded and
  Linux, Windows and macOS are all complete on the release (assets of earlier runs count).
- With a platform missing it **stays a draft**; the build ends unstable and says which. Build the rest later
  (`PLATFORMS=...`), or tick `ALLOW_PARTIAL` to publish it anyway. Apps on a missing platform then find no update.
  With the default `linux` only, every final release therefore stays a draft until you do one of the two.
- Publishing an older version again does not move "latest" back.
- Pre-releases are published at once and are never "latest" (unchanged).

Re-running a published final release:

- The publish stage turns it into a draft first and writes the hidden comment
  `<!-- zeima-release: was published -->` into the release notes. Until the stage ends, "latest" is the previous release
  (apps see no update, download links to this version fail; with no earlier final release the update check fails).
- It is published again at the end, also with a platform missing and without `ALLOW_PARTIAL`, and the comment is
  removed. This also happens when a step fails or the build is aborted, if the release is intact: it has a
  `latest.json`, every entry points at an existing asset, and each listed platform has all its files.
- **An upload that stops half way leaves it a draft**: replaced assets have new ids, so the old `latest.json` points at
  nothing. The same holds if the upload of `latest.json` fails. Run the **same platforms** again (building others only
  could pair a new signature with an old installer). The comment is still there, so that run publishes it.
- If the agent or controller is lost during the stage, nothing can restore it then: it stays a draft with the comment,
  and the next run that reaches the publish stage publishes it. By hand: check `latest.json` against the assets,
  publish, and remove the comment.
- To withdraw a release on purpose, remove the comment if present; otherwise a later run publishes it again.
- A pre-release has no draft step: while a re-run replaces its assets, its `latest.json` briefly (after a failure:
  until a successful run) points at deleted assets. The app does not read it.

Repository requirements: GitHub's **immutable releases** setting must be off, because it forbids replacing assets and
turning a release back into a draft.

### Running parts again

Open the tag's job and use *Build with Parameters* (offered after its first run):

- **Only the add-ons:** tick `ADDONS_ONLY`.
- **One failed or later platform:** `PLATFORMS=windows`. Its assets are replaced, `latest.json` is rebuilt from the
  release's signatures, and other platforms' entries stay. The add-ons follow if the selected platforms succeed. The
  release is published once all three platforms are on it (see above).

## Differences from GitHub Actions

- All Linux jobs run on Ubuntu 22.04 (GitHub uses `ubuntu-latest` for all but the Rust and release builds).
- Agents are persistent: CI keeps Cargo `target` folders as its cache; release builds start from a clean tree.
- Installers are uploaded after all platform builds have ended, not as each finishes. A platform that waits for an agent
  or builds longer than `ZEIMA_PLATFORM_TIMEOUT_MINUTES` fails alone and the others are published. The verify, create,
  publish and add-on stages need `zeima-release-linux` and wait for it.
- A release build fails if an expected installer or signature is missing.
- Releases of one tag queue; different tags may run at the same time (as on GitHub).
- No coloured Cargo output.
