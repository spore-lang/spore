# Platform projects and event loops

Run the console project from the repository root.

```sh
cargo run --locked -p spore -- check examples/platform/spore.toml
cargo run --locked -p spore -- run examples/platform/spore.toml -- "hello"
```

The [application](src/main.sp) imports `cli` and defines a private
`main(args: List[Str]) ~> cli.Exit`. It prints its one user argument
without adding a newline. The first item in the argument list is the
application package name. An output failure returns status 1. Missing,
extra or non-UTF-8 arguments return status 2. Arguments following `--`
belong to the application, including option-looking strings.

The console target owns stdout and the process result. The launcher
checks that the result is in 0 through 255. `spore check` accepts
`--json`. Running a manifest rejects both `--json` and
`--allow-file-read`. The standalone file mode still offers the explicit
Unix `os.FileRead` capability.

## Package sources

The [project template](../../crates/spore/src/exec/template/spore.toml)
selects `basic-cli` as its platform and declares a registry dependency (see
the Draft 2020-12 JSON Schemas for
[manifests](../../schemas/spore-manifest.schema.json),
[inline scripts](../../schemas/spore-script.schema.json) and
[lockfiles](../../schemas/spore-lock.schema.json)):

```toml
[dependencies]
basic-cli = "=0.0.1-alpha.4"
```

Spore 0.0.1-alpha.6 uses `basic-cli` 0.0.1-alpha.4. Its `command.sp` supports
`Str.scalars : Str -> List[Scalar]`. Earlier 0.0.1-alpha.3 uses explicit guards
instead of reading a pattern binding in the same tuple condition (when upgrading
from 0.0.1-alpha.2, move such dependencies and conditional effects into guards
or nested `if` expressions; from 0.0.1-alpha.1, also remove the `case` markers
inside `cases`). Set the requirement above and run `spore update --dry-run` before `spore update`
against an index containing both the locked and requested versions. Do not
edit the cached package or the old lock by hand.

For ordinary libraries, `"0.2.0"` and `"0.2"` accept compatible releases below
0.3.0. Requirements use Cargo's SemVer rules, including explicit opt-in for
prereleases. The [Git index](https://github.com/spore-lang/spore-registry)
contains version records, not executable installation instructions. To review
a different index, set `SPORE_REGISTRY` to the absolute path of a trusted
Git checkout; only its committed `HEAD` is read, not working-tree edits.

Run `spore search` anywhere to list packages and tools. `spore search cli`
matches a case-insensitive substring of the name. Results list packages
(including platforms) first, then tools, sorted by name within each group.
Each shows the newest active stable version or, if none, the newest active
prerelease. A search result is not a compatibility check: `spore add` still
requires explicit opt-in to prereleases.

`spore search --json` returns an array of `kind` (`package` or `tool`), `name`,
`version`, `git`, `rev`, `sha256`, `directory` (tools only) and `dependencies`
(when nonempty). No matches gives `[]`. Search reads the committed index only;
it does not fetch package sources, write a lock or install a tool.

Run these commands inside an application or pass its directory or manifest last:

- `spore add NAME[@REQUIREMENT]` adds a new direct dependency. Without a
  requirement it writes the chosen stable version as a compatible range.
  It prefers existing pins, preserves manifest comments and does not choose
  a platform for you. Edit existing requirements in `spore.toml` instead.
- `spore remove NAME` removes a direct registry, path or Git dependency
  from `spore.toml` and syncs the remaining graph.
  It prefers compatible pins, keeps packages still needed transitively and
  leaves shared sources alone. It cannot remove the selected platform.
  For scripts, edit the header directly and run `spore sync --script FILE.sp`.
- `spore fetch` resolves the graph if the application needs a registry
  package and has no lock. Otherwise it restores the locked sources without
  reading the index and rejects a stale lock. Review and commit
  [spore.lock](../../crates/spore/src/exec/template/spore.lock).
  A lock records the direct requirements, dependency edges of local and Git
  inputs, and each registry version, source commit, SHA-256 and dependencies.
- `spore sync` works like `fetch` when the lock is missing or up to date.
  If the application, a local package or a Git package changes its
  dependencies, `sync` resolves the new graph, preferring compatible pins
  and dropping unused ones from the lock. It does not edit the manifest
  or prune shared sources.
- `spore sync --locked` and `spore fetch --locked` require a matching lock
  for registry dependencies. Neither writes the lock nor reads the index.
  Both can still download missing sources. For an inline script, use
  `spore sync --locked --script FILE.sp` with its own `FILE.sp.lock`.
- `spore why NAME` explains a locked selection offline. It shows the selected
  version and each reverse dependency edge once, including the requirement,
  Git pin or path. Local and Git inputs must be available; registry source
  snapshots are not needed. Use `--json` for `name`, `version` and `edges`.
- `spore sync --dry-run` previews the lock changes `sync` would make. A
  matching lock needs no index. Add `--locked` to reject a missing required
  lock or a stale one. Use `spore update --dry-run` to preview upgrades instead.
  Both previews can read the Git index when resolving, but neither writes
  project files nor downloads package sources. Fixed Git inputs must already
  be available. A preview does not verify source integrity or build the project.
  `--json` prints `lock_changed` and `changes` to stdout. Each change has
  `name`, `from` and `to` (null for an addition or removal). If only the
  requirements change, `lock_changed` can be true with no version changes.
- `spore update` looks for newer compatible releases even if the lock
  matches. It skips yanked versions. `sync`, `add` and `remove` may keep a
  yanked version already pinned, but never select one for the first time.
  A changed or missing published pin is an error, not a replacement release.

Projects locked to `basic-cli` 0.2.0 can still use `spore fetch --locked`.
To migrate, install the Alpha toolchain, change the requirement in `spore.toml`
to `=0.0.1-alpha.1` and run `spore update --dry-run`. If it reports
`registry removed 'basic-cli@0.2.0'`, follow the [registry migration instructions](https://github.com/spore-lang/spore-registry#moving-to-the-alpha-toolchain)
to run both the preview and `spore update` against the last index containing
both versions. Review the plan before applying it. Commit the manifest and lock
together; do not discard other pins. This is an intermediate step. Then use
the current index to upgrade from 0.0.1-alpha.1 as described above.

If a pre-launch lock reports `registry changed immutable release 'basic-cli@0.2.0'`,
compare `[packages.basic-cli]` with the [original 0.2.0 record](https://github.com/spore-lang/spore-registry/blob/90be2396294df5120044532355af92b51085e404/packages/basic-cli/0.2.0.toml).
Only if the old `rev` is `a458cd61eda934c94a3af021f3bfac7503d5f141` and all
other fields match, replace just `rev` with the record's commit. Run
`spore fetch --locked` and review the one-line diff before migrating.

Spore chooses one version per name across the graph. It tries package names in
lexical order and, after any preferred pin, compatible versions newest first,
backtracking on conflicts and cycles. Resolution stops after 10,000 decisions.
If resolution, source verification or a download fails, the previous lock stays
intact. Review the manifest and lock as trusted inputs. They cannot grant access
to files or processes, load a native library or change the installed provider.

Use `{ path = "../library" }` for joint development or `{ git = "https://github.com/OWNER/REPO", rev = "FULL_COMMIT_ID" }`
for an unpublished pin (40 lowercase hex digits). A local path stays live;
commit its contents separately. A Git dependency cannot request local paths.
Registry packages can only depend on registry versions. Git and path projects
without registry dependencies need no lock. Keep pinned commits reachable;
there is no fallback to a branch, tag or different source.

Project dependency resolution may use Git during `add`, `remove`, `fetch`, `sync` and `update`.
[Publication](#signed-publication) also uses Git. Spore reads regular Git blobs
for `spore.toml` and flat `src/*.sp` files, never a mutable checkout, submodules
or build scripts. It verifies the registry digest and the source manifest's
name, version and dependencies before accepting a release. `check`, `test`,
`build` and `run` verify local sources offline. A verified [native cache hit](../../README.md#sharing-native-builds-across-checkouts)
can skip elaboration in `build` and `run`. Set `SPORE_HOME` to an absolute
directory to isolate the default `~/.spore` cache: `git/` holds Git objects and
pin snapshots; `registry/sha256/` holds source snapshots addressed by content.
A checksum is not a signature. Run `spore fetch` to restore damaged snapshots.

For compiler tests `mise run test` prepares the cache under `.artifacts/`;
before invoking `cargo test` directly, run
`cargo run --locked -p spore -- fetch --locked crates/spore/src/exec/template` once.

## One package with a library and tool

A [v2 release](https://github.com/spore-lang/spore-registry/blob/main/TARGETS.md)
has one owner, version and signed tag. Omit `package.type` and give each
target a separate directory. For example, put public module `talk.sp` under
`src/` and import `talk` and `cli` from `cmd/main.sp`.

```toml
[package]
name = "talk"
version = "1.0.0"

[library]
path = "src"
exposes = ["talk"]

[tool]
entry = "cmd/main.sp"
platform = { name = "basic-cli", version = "=0.0.1-alpha.4" }
```

Run `spore sync` in the tool project. It pins the sibling library and selected
platform under `roots.tool.packages` in a format 2 lock. Edit requirements in
the appropriate target's `dependencies` table and repeat `spore sync` after
changing the sibling sources. Commit the manifest, lock and sources together.
If a tool uses one external package as both platform and library, even
through a transitive library dependency, the lock records one version
and both target digests. `spore sync` prefers that version. Use `spore update`
to move both targets to a newer compatible version.
`spore sync --locked` restores a tool project against one registry snapshot
without updating its pins. Subsequent `spore check .` and `spore run .` use
only local data. A package containing only a library or platform needs a
consuming application for an executable check.

Register the targets under `publishers/packages/talk.toml`. Use `spore publish
--dry-run` before signing with `spore publish`. The registry verifies the lock
and projects a separate `.tar.gz` per target. `spore install talk` follows the
published tool lock. `spore x talk` uses the prepared version offline. Neither
changes the calling application's lock.

An application that needs only `talk` adds `talk = "^1.0.0"` under its own
`[dependencies]`. Its format 1 lock records the library descriptor and archive
digest. The tool and its platform stay out of that dependency graph. The
client checks compressed size, SHA-256, paths, manifest and the logical target
digest before caching. Archive contents never select native providers.

## Registry tools

`spore x`, `sporex` and `spx` share one parser. Use `spx ./app` for a local
project or `spx script.sp` for a standalone script. A bare name never searches
the working directory, its dependencies or `PATH`. The target ends runner
options; one `--` immediately after it is optional. Later arguments belong
to the program, even `--help`, `--fetch` and grant flags.

Each [registry tool](https://github.com/spore-lang/spore-registry) pins both
its application source and its platform. Adding a newer platform to the
index does not update a tool's lock. For the new branch syntax,
[run the migrated applications by path](../../README.md#run-a-tool-without-adding-a-dependency)
or select a compatible tool release.

Use `spore install NAME` to fetch, verify and build a compatible registry
tool **without running it**. Then `spx NAME` runs it offline. This uses the
same version selection, lock checks and cache as `spx --fetch`, not a second
installation on `PATH`. It takes no application arguments or host grants.
`spore install NAME@X.Y.Z` prepares only that version; run it with
`spx NAME@X.Y.Z`. Neither form edits the calling project. A failed install
does not change the default. Repeat `spore install NAME` to upgrade it;
`spore update` changes a project's lock, not installed tools.

`spore uninstall NAME` removes all local versions prepared by `install` or
`spx --fetch`. Use `spore uninstall NAME@X.Y.Z` for just one exact version,
not a range or `@latest`. Removing the default clears the selection: run a
remaining version by its exact name or use `spore install NAME` to select a
new default. Uninstall works offline, even if sources are missing. It only
removes tool receipts and the corresponding default, never project files,
shared sources or build caches. A missing tool or version is an error.

The indexed `semver@0.0.1-alpha.2` requires `basic-cli` 0.0.1-alpha.3.
Use Spore 0.0.1-alpha.5 for these commands.

```sh
spore search semver
spore install semver@0.0.1-alpha.2
spx semver@0.0.1-alpha.2 compare 1.0.0-rc.1 1.0.0
```

- `--fetch NAME` and `--fetch NAME@latest` ignore yanked releases and choose
  the newest stable release, or the newest prerelease if no stable one is active.
  A successful build sets the offline default for `spx NAME`.
  Failed checks, incompatible hosts and build errors leave
  the previous default intact. The tool's own exit status does not undo the selection.
- `--fetch NAME@X.Y.Z` prepares that **exact** version without moving the
  default. Explicit prereleases are allowed. There are no version ranges for
  tools. With `spx`, `@latest` requires `--fetch`.
- Without `--fetch`, only prepared versions run, without contacting Git. An
  already prepared release remains usable after a yank. Missing or damaged
  sources are errors. Use `spore install NAME@X.Y.Z` to restore an active
  release. Every `spx --fetch` invocation also **runs the tool**.

A tool is an application with one default entry and a committed registry-only
lock. The tool digest includes `spore.lock`. On fetch every pin must match an
active package record from the same index tree. The runner stores version
receipts under `$SPORE_HOME/tools/`, shares content-verified source snapshots
and never modifies the caller's manifest or lock. Treat this cache and the
index as trusted local inputs. Even on a native cache hit, Spore verifies the
tool sources and pins and uses only this invocation’s grants. This is not an OS sandbox.

## Signed publication

This requires an opted-in [registry](https://github.com/spore-lang/spore-registry).
Without `publish.toml` on its `main` branch, the public client still reads
releases from `main` and refuses to publish. With the marker, it reads policy
from `main` and all release records from a single `index` commit. If that
fetch fails it does not fall back to old pins. Locked restoration is unchanged.

Register the name, public GitHub repository, role and OpenPGP primary key
fingerprint by registry PR. Libraries and platforms live at the repository
root. Register each tool separately, including its directory (empty for the
root). Use only registry dependencies. Tools need a single default entry and
a committed `spore.lock` with active pins. Test first: publication checks
metadata, not compilation, host compatibility or runtime permissions.

For a package that needs a particular compiler, set `requires-spore` in
`[package]`, for example `requires-spore = ">=0.0.1-alpha.3"`. Use the same
requirement syntax as registry dependencies. Preview and submission check
the installed compiler. The signed source includes the original requirement.
Consumers check it when loading the package, including from a lockfile.
`--status` can still inspect a release from a different compiler version.

```sh
spore publish --dry-run              # inspect HEAD, no signature or push
spore publish                        # submit the root project
spore publish --status --json        # check this exact revision
spore publish --dry-run apps/echo    # preview a registered tool
```

All three modes accept `--json` and a directory or manifest. Commit the
version in `spore.toml` and the source changes first. Preview and submit
reject dirty inputs. Status uses the commit even if local edits exist.
Public submission needs Git, `gpg`, `curl` and an `origin` that pushes only
to the registered repository (HTTPS or `git@github.com:OWNER/REPO`, optionally
ending in `.git`). The CLI pushes only the signed tag, for example
`spore/tools/echo/v1.0.0`. It uses the same OpenPGP identity to sign a separate
HTTPS submission for that tag object. Pushing the tag alone does nothing.

After acceptance the CLI polls for up to 30 seconds. `--status` checks the
index first and, if needed, queries the receipt for the annotated tag at
this commit. It never signs or submits. An indexed version keeps its original
repository even after a transfer or removal of its publisher.

A fresh CI checkout can query or retry at the **same commit**. If the tag is
missing locally, Spore looks up that exact tag in the registered repository.
A retry verifies its target, signed contents and signer before signing a new
submission. It does not install a local ref or move an existing tag. A failed
lookup is an error, not permission to create a replacement tag.

- Exit 0: `preview` shows the planned tag, URL, commit and digest. Only
  `published` confirms an exact, active Git index record.
- Exit 3: `accepted` means the registry saved the request. Check again later.
  `unpublished` means no matching pin and no receipt or tag to look up.
  Neither is confirmation of a release.
- Exit 1: `error` includes local failures and a definite failure to submit.
  `unknown` means the result could not be confirmed, for example after a
  timeout. Check status first. To retry, run `spore publish` at the same
  commit: it reuses the tag and signs the submission again. For `rejected`,
  inspect the reason. If the inputs need changing, use a new version.

Keep the commit reachable. Never move a release tag or reuse a withdrawn version.

### GitHub Actions

Use [setup-spore](https://github.com/spore-lang/setup-spore) to install the
compiler, then run the same commands as locally. For example, in a read-only
job for a registered tool after activation:

```yaml
permissions:
  contents: read
steps:
  - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
    with:
      persist-credentials: false
  - uses: spore-lang/setup-spore@6d8a0063017336adc67456f54b45ca88bd7886b2 # v0.1.0
    with:
      version: 0.0.1-alpha.6
  - run: spore fetch --locked
  - run: spore test
  - run: spore publish --dry-run
```

Use a separate, protected release job on a trusted commit for `spore publish`.
Only that job needs permission to push the source tag and access to the
registered signing key. Configure Git's tagger identity and signing key there,
not in setup or a pull request job. No registry token is needed. Check the
exit status; do not turn exit 3 into success. CLI 0.0.1-alpha.4 and later can
recover the original tag in a shallow checkout. With 0.0.1-alpha.3, fetch it before
querying or retrying (`fetch-depth: 0` on checkout).

### Local rehearsal

For isolated testing, `SPORE_REGISTRY` still reads **only** a trusted
checkout's committed `HEAD`. Publication requires a local scope and the
registration and records in that snapshot. `pending` (exit 3) means a local
tag only: no push or HTTP request. A local signature cannot authorize a public release.

### Deliver a text provider on Unix

A v2 platform target pins the portable interface. The launcher may separately
choose a native process for a specific compressed platform archive. This profile
supports exactly `run: () ~> Int`, one `() ~> Str` operation and one
`Str ~> Bool` operation. For a Spore implementation, see the
[write provider](../write-cli/README.md).

The provider author prepares a directory for a single OS and architecture.
Include the executable, any interpreter and libraries it needs, and a
`worker.json`. Use the release's platform `archive-sha256` for `archive`,
and the platform target string for `protocol`. Replace the placeholder
with the actual lowercase digest.

```json
{
  "package": "tiny-console",
  "version": "1.0.0",
  "archive": "<platform archive SHA-256>",
  "protocol": "tiny-console-v2",
  "os": "macos",
  "arch": "aarch64",
  "read": "greeting",
  "write": "write",
  "runtime": "native",
  "executable": "bin/tiny-console",
  "args": [],
  "libraries": ["lib/libtinyio.dylib"]
}
```

Run `spore host pack provider -o tiny.tar.gz` on the target system.
It rejects links, special files, missing declared libraries and a missing
or non-executable entry. Deliver the resulting archive and communicate its
printed digest through a trusted channel. The archive is separate from
the registry's source targets. A digest authenticates the chosen bytes
only if the user trusts its origin.

```sh
spore host install tiny.tar.gz --sha256 "$DIGEST"
spore sync --locked app
spore audit --host "sha256:$DIGEST" app
spore run --host "sha256:$DIGEST" app
spore build --host "sha256:$DIGEST" --output hello app
```

An explicit HTTPS URL also works with `host install`. Installation verifies
the bundle without running it. The launcher checks the cached bytes, package,
version, target, platform archive, and operation signatures. Use `--host`
before the name in `spore install` and `spore x`. The native executable
embeds the selected worker and needs no installed copy.

**Trust the worker as a local program.** It is unsandboxed. Audit reports
`process.unsandboxed` and the selected digest. Spore cannot inventory system
calls made inside an external executable. The child starts with an empty
environment in a private directory, with a duplex socket on descriptor 0.
Standard output and error are inherited.

Each frame starts with a four-byte big-endian payload size, at most 1 MiB.
The initial frame in this example is the exact UTF-8 string
`pf-worker/1 tiny-console-v2 greeting:()->Str write:Str->Bool`.
The launcher sends `G` and expects UTF-8 bytes, or `W` followed by UTF-8
bytes and expects a single byte of value 0 or 1. On `Q` the worker must exit
successfully without replying. The startup read timeout is 30 seconds, later
socket operations have a 5-second timeout, and shutdown allows 3 seconds.

## Select and connect a platform

1. The [application manifest](spore.toml) names one direct platform
   dependency and selects an entry file and binding. An entry may also
   be a record of callbacks. Every package supplies its name, version
   and type. The resolver reads local, Git or locked registry sources and flat
   `src/*.sp` modules. Local module names are ASCII identifiers.
   Two importers share a declaration only when the resolver selects the
   same package instance. Local paths resolve to canonical roots; changing
   the spelling of a path does not create a new instance. Copying the same
   module into a different package gives its types distinct identities.
   Neither matching source bytes nor a common version grants platform access.
2. The [platform manifest](console/spore.toml) selects a target, the
   contract module and adapter, the private host module and the public
   modules in `exposes`. A second platform or conflicting source for one
   package is an error. Target names identify in-process host protocols.
   These keys and the native representation are experimental.
3. The checker resolves each import in its package. Only whole-module
   imports such as `import cli;` are available. The [public API](console/src/cli.sp)
   can import [native](console/src/native.sp). An application cannot
   import that module or reach it through `cli.native`. A same-named
   application file has its own identity and requires its own bodies.
4. The checker validates the selected binding as an argument to
   [connect](console/src/bridge.sp), using ordinary type conversion.
   The host provides implementations of the private module's declarations
   and specifies the public export fields it expects. Source identity,
   target, module, operation names, argument and result types, purity
   and both sets of names must agree before execution.
5. Each instance owns its host state and runtime values. Instantiation runs
   the pure adapter once. Its closures can call runtime operations later.
   In the console project, only the exported `run` reads argv, invokes
   the application and translates its exit value.

An ordinary library sees its own modules and those of its direct library
dependencies. A platform-specific library declares the same
`[project].platform` and direct platform dependency. The application
also has to list that library in `[project].platform-packages`.
A library can always be given a narrower callback explicitly. A visible
operation can still be denied by the instance or fail at the device.

## Run a Unix basic-cli application

The launcher binds a fixed native interface to the selected Spore sources.
Review those sources and the application before opting in: the permissions
apply to the entire instance. There is no dynamic plugin loading. Console
output, argv and cancellable monotonic delays are available by default.
File input, file output, terminal prompts and process execution are off by default.

- `spore run --allow-argv-read APP -- file1 file2` permits stdin (`-`) and
  the literal path arguments. This is not a directory sandbox: ordinary OS
  path resolution, including symlinks, still applies.
- `--allow-output-file` lets the caller save stdout to one new file using
  the [output prefix](#save-stdout-on-success). The application cannot select
  the destination.
- `--allow-terminal` permits reading a submitted line from `/dev/tty`, not a
  redirected stdin. EOF before a newline is not confirmation.
- `--allow-argv-exec '1,:::'` skips one argument after the program name and
  splits the rest at exact `:::` tokens. Each resulting absolute command and
  argument vector is allowed once with empty input and environment, in the
  current directory. Only use trusted arguments. The invoked programs are
  **not** sandboxed. A manifest cannot grant these permissions.

The [provider](../../crates/spore-batch/src/cli.rs) uses instance-local
handles, reads at most 4096 bytes at a time and flushes each write. It shares
nine worker slots between timers and captured processes. Losing a race wakes
a parked timer without spawning a subprocess. The [batch limits](../batch/README.md)
on capture and direct-child cancellation apply here too.

### Save stdout on success

Use a fresh filename for each run. The first `--` in the project command
ends options for `spore run`. A standalone executable takes the prefix directly.

```sh
spore run --allow-output-file examples/semver -- --output-file first.txt -- validate 1.0.0
spore build --allow-output-file examples/semver -o target/validator
target/validator --output-file second.txt -- validate 1.0.0
```

With the grant, the launcher consumes only a leading `--output-file PATH --`
before forming application argv and deriving read or command permissions.
Supply a UTF-8 path in an existing trusted directory. Without the prefix,
output goes to stdout. To pass a literal prefix as data, put an extra `--`
before it. Without the grant, all these arguments go to the application
unchanged. The executable and its cache key contain the grant alone.

Text, integers and raw bytes share the same staged output. Stderr stays
separate. The launcher publishes the file, even if empty, only after all
output writes succeed and the application finishes with exit code zero.
It follows parent symlinks once and keeps that directory open. The filesystem
must support hard links. An existing destination, including a dangling symlink,
causes failure even if it appears during execution. Ordinary failures discard
the temporary file. Abrupt termination may leave it in the directory.

## Supply an event-driven host

```sh
cargo run --locked -p sporec-driver --example platform_events -- 1 2 3
```

The [Rust host](../../crates/sporec-driver/examples/platform_events.rs)
starts two instances of the [same application](../events/src/inbox.sp).
They share an event queue. Each has its own output buffer. The result is
`[["1","3"],["2"]]`. The [platform](../events/mailbox/src/messages.sp)
builds a single-request `task.Driver` from its own [queue operations](../events/mailbox/src/queue.sp).
Posting commits the message before the acknowledgement is consumed.
Both instances can suspend before the host starts draining the queue.

- Use [`Checked::load`](../../crates/sporec-driver/src/platform/mod.rs)
  to read a snapshot. Supply the expected canonical platform path,
  package, version, module and target in `Origin`. Register typed Rust
  callbacks and exports in `Bindings`, then call `link`. A manifest
  never loads arbitrary native code. The built-in launcher offers the
  console provider to a selected source using `spore-console-v1` and
  `native`. On Unix it also implements `spore-basic-cli-v1` for
  `basic-cli` 0.0.1-alpha.4. The provider also recognizes 0.0.1-alpha.3,
  0.0.1-alpha.2, 0.0.1-alpha.1 and 0.2.0, but their sources must still parse
  and type-check.
  For a CLI exporting `run: () ~> Int`, an explicit [Spore provider
  profile](../write-cli/README.md) can bind the operations to a single
  stdout capability. Other targets use the Rust embedding API.
- The external interface supports `Unit`, `Bool`, arbitrary-precision
  `Int`, `Str`, `List[Str]`, [bytes](#carry-binary-data)
  (`List[Byte]` with `Byte` an alias of `numeric.U8`) and
  [resource handles](#admit-an-operation-on-a-handle). Hosted declarations
  are monomorphic `pub extern fn` runtime signatures without bodies. Legacy
  `pub fn` signatures here count as implicit externals. An export record
  exposes public callable fields. Spore callbacks, records and proofs
  stay on the Spore side. A checked signature cannot guarantee that a
  host wrote the promised bytes or observed its cancellation contract.
- An [instance](../../crates/sporec-interp/src/platform.rs)
  accepts one active export call at a time. `start` runs until return or
  a pending operation. A callback can return `Poll::Ready` or save its
  `Wake`, queue the event and return `Poll::Pending`. Call `resume` with
  that wake and a typed reply. A stale, foreign or mistyped event leaves
  the pending call intact. `run` drives the same steps using a wait
  function. If waiting fails, use `pending_wake` to resume the same
  invocation. Temporary `Ref` cells live across suspensions until the
  export returns. Host state lives across invocations. Keep the instance
  alive until the export returns, then call `close`.
  Dropping a suspended interpreter abandons that execution.
- The shared task executor retains the continuation, active requests,
  queued completions and cleanup obligations while a driver call is
  pending. It cannot close a waiting instance. The host is responsible
  for eventually answering, including confirming actual cancellation.
  A wake identifies one host call. A ticket identifies one submission.
  A host handle can be used for multiple operations until close begins.

The [contract tests](../../crates/sporec-driver/tests/platform/contract.rs)
cover package access, application records and link failures. The
[executor tests](../../crates/sporec-driver/tests/platform/executor.rs)
compare immediate replies, blocking waits and callback-driven execution
at every operation, including cancellation and nested release.

## Run processes and CPU jobs

The [Unix batch example](../batch/README.md) uses the same executor with
real child processes and workers. Its host checks each instance's grants,
retains bounded binary output and joins cancelled workers before reporting
completion. Its application imports an ordinary Spore stream package.

## Combine a buffer service and a clock

Run the [Rust host](../../crates/sporec-driver/examples/platform_resources.rs)
from the repository root.

```sh
cargo run --locked -p sporec-driver --example platform_resources
```

The sample prints the result, the host calls in commit order, and the
bytes it returned.

```json
["320", ["open", "close", "stale", "open", "stale", "tick", "read", "close"], [20, 0, 255]]
```

The [public service](../services/memory/src/service.sp) declares one
`Request` and one `Reply(q)`. `Read` returns `HandleResult[List[os.Byte]]`,
`Tick` returns `Int` and `Close` returns `HandleResult[Unit]`. Every
request uses the same `Task[Request, Reply, A]` tree and executor.
The [test driver](../services/memory/src/bridge.sp) chooses the newest
queued request first. It commits work only when it takes a ticket off
the queue, so an earlier cancellation can safely discard that ticket.

1. The [application](../services/src/main.sp) returns a closure holding
   a handle. The bracket releases the buffer before delivering the
   closure. A subsequent read returns `StaleHandle`.
2. A new buffer reuses the slot. In `race(tick, read(old))` the old read
   wins with `StaleHandle`. The executor cancels the queued tick.
3. `All` asks for the new buffer's first byte and a tick. The tick
   completes first. The result list still contains `[20, 3]`, giving
   `20 + 100 * 3 = 320`. The second bracket then closes the new buffer.

### Implement a driver

Both `submit` and `submit_cleanup` now accept an executor-issued
`Ticket` and return `()`. Store that ticket alongside the host operation,
use `t.request` to dispatch and `t.same(u)` to find the right submission.
Two reads of identical data receive distinct tickets. Return the original
ticket with a `Reply(t.request)` in `Completed`. A nonblocking `poll` can
return `Pending`. A blocking or suspended `wait_any` must return `Ready`
when it returns control to the executor. Returning `Pending` at this
point fails the driver protocol.

The executor consumes the completion right on receipt, including when
it buffers the reply during cleanup. A cancelled acquisition can still
have committed. In that case return `AlreadyCompleted` with its reply
so the executor can release it. A copied ticket cannot complete twice.
The host remains responsible for the truth of the payload.

### Admit an operation on a handle

Keep a fresh [`Resources<T>`](../../crates/sporec-exec/src/platform/resources.rs)
in each instance's host state. Use separate tables for services with
different authorities. `insert` returns an opaque `Handle`. A native
operation taking `HostHandle` must return `HandleResult[A]`, encoded by
`Abi::HandleResult(Box::new(...))`. A stale name returns
`DataValue::StaleHandle` with the expected success type, so Spore can
match it and continue cleanup. Providers must check the table on every use.

- `acquire` validates table identity, slot, generation and liveness under
  one exclusive borrow. Keep its lease until the operation completes or
  cancellation is confirmed, including across suspension.
- `begin_close` rejects new admissions. Keep the unique `Closing` token.
  If `finish_close` returns `Poll::Pending`, retry when the outstanding
  leases drain. Disposal precedes reuse. Generation exhaustion retires
  the slot. A stale token cannot close a replacement.
- See [handle admission tests](../../crates/sporec-driver/tests/platform/handles.rs)
  for foreign instances, suspended reads and type-checked recovery.

### Carry binary data

Use `import os;` and `List[os.Byte]` in the [host declarations](../services/memory/src/native.sp).
The checked channel uses `Abi::Bytes` and `DataValue::Bytes(Vec<u8>)`
with explicit length. The VM exposes the same list constructors as for
a Spore value. An integer list, a similarly named type or a text reply
cannot substitute for that channel. [Buffer tests](../../crates/sporec-driver/tests/platform/bytes.rs)
cover the full octet range, embedded NUL, invalid UTF-8 and large buffers.
Text conversion is explicit. The ordinary [Spore library](../../stdlib/os.sp)
folds `Str.scalars` into UTF-8 bytes for `os.Path.from_text`.
