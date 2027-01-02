## Pure offline release verification kernel (SemVer/PEP440, matrices, manifest, install.sh, SHA256SUMS).

import json;
import mycelium;
import text;

pub type Options {
    pub field dist_dir: Str;
    pub field expected_tag: Str;
    pub field expected_commit: Str;
    pub field expected_repo: Str;
}

pub type SemVerInfo {
    pub field pep440: Str;
    pub field prerelease: Bool;
}

pub type ExpectedPythonAsset {
    pub field asset: Str;
    pub field kind: Str;
    pub field platform: Str;
}

pub type ChecksumEntry {
    pub field name: Str;
    pub field digest: Str;
}

type AssetRef {
    pub field asset: Str;
    pub field size: Int;
    pub field sha256: Str;
}

type NativeEntry {
    pub field target: Str;
    pub field file: AssetRef;
}

type PythonEntry {
    pub field kind: Str;
    pub field platform: Option[Str];
    pub field file: AssetRef;
}

type Manifest {
    pub field repository: Str;
    pub field version: Str;
    pub field pep440_version: Str;
    pub field tag: Str;
    pub field prerelease: Bool;
    pub field git_sha: Str;
    pub field native: List[NativeEntry];
    pub field python: List[PythonEntry];
    pub field installer: AssetRef;
}

pub fn native_targets() -> List[Str] {
    [
        "x86_64-unknown-linux-musl",
        "aarch64-unknown-linux-musl",
        "aarch64-apple-darwin",
    ]
}

pub fn wheel_platform_labels() -> List[Str] {
    ["linux-x86_64", "linux-aarch64", "macos-arm64"]
}

pub fn native_archive_name(version: Str, target: Str) -> Str {
    text.concat(["spore-", version, "-", target, ".tar.gz"])
}

fn is_canonical_nat(s: Str) -> Bool {
    if s == "0" {
        true
    } else {
        match Str.scalars(s) {
            List.Item { value: let first, rest: let tail } => {
                let code = Scalar.to_int(first);
                if code >= 49, code <= 57 {
                    List.fold_left[Scalar, Bool](
                        (ok, c) => text.both(ok, text.is_digit_code(Scalar.to_int(c))),
                        true,
                        tail
                    )
                } else {
                    false
                }
            },
            List.Empty {} => false,
        }
    }
}

fn map_pre_kind(kind: Str) -> Option[Str] {
    if kind == "alpha" { Option[Str].Some { value: "a" } }
    else if kind == "beta" { Option[Str].Some { value: "b" } }
    else if kind == "rc" { Option[Str].Some { value: "rc" } }
    else { Option[Str].None {} }
}

fn invalid_version_err(version: Str) -> text.Result[SemVerInfo] {
    text.err[SemVerInfo](
        text.concat([
            "Unsupported release version '",
            version,
            "'; expected MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH-(alpha|beta|rc).N",
        ])
    )
}

pub fn semver_to_pep440(version: Str) -> text.Result[SemVerInfo] {
    let split = match text.split_once_code(version, 45) {
        text.SplitResult.NotFound {} => (false, version, ""),
        text.SplitResult.Split { before: let base, after: let pre } => (true, base, pre),
    };
    match text.split_all_code(split.1, 46) {
        List.Item {
            value: let major,
            rest: List.Item {
                value: let minor,
                rest: List.Item { value: let patch, rest: List.Empty {} },
            },
        } => if is_canonical_nat(major), is_canonical_nat(minor), is_canonical_nat(patch) {
            if text.not(split.0) {
                text.ok[SemVerInfo](SemVerInfo { pep440: split.1, prerelease: false })
            } else {
                match text.split_all_code(split.2, 46) {
                    List.Item {
                        value: let kind,
                        rest: List.Item { value: let num, rest: List.Empty {} },
                    } => match map_pre_kind(kind) {
                        Option.Some { value: let mapped } =>
                            if is_canonical_nat(num) {
                                text.ok[SemVerInfo](SemVerInfo {
                                    pep440: text.cat3(split.1, mapped, num),
                                    prerelease: true,
                                })
                            } else {
                                invalid_version_err(version)
                            },
                        Option.None {} => invalid_version_err(version),
                    },
                    _ => invalid_version_err(version),
                }
            }
        } else {
            invalid_version_err(version)
        },
        _ => invalid_version_err(version),
    }
}

fn has_matching_tag(tags: List[Str], prefix: Str, suffix: Str) -> Bool {
    List.fold_left[Str, Bool](
        (found, tag) => text.either(found, text.both(text.starts_with(tag, prefix), text.ends_with(tag, suffix))),
        false,
        tags
    )
}

pub fn matches_wheel_platform(filename: Str, label: Str) -> Bool {
    match text.strip_suffix(filename, ".whl") {
        Option.None {} => false,
        Option.Some { value: let stem } => {
            let parts = text.split_all_code(stem, 45);
            let last_opt = List.fold_left[Str, Option[Str]]((_, x) => Option[Str].Some { value: x }, Option[Str].None {}, parts);
            match last_opt {
                Option.Some { value: let platform_part } => if text.length[Str](parts) >= 5 {
                    let tags = text.split_all_code(platform_part, 46);
                    if label == "linux-x86_64" {
                        text.both(has_matching_tag(tags, "manylinux", "_x86_64"), has_matching_tag(tags, "musllinux", "_x86_64"))
                    } else if label == "linux-aarch64" {
                        text.both(has_matching_tag(tags, "manylinux", "_aarch64"), has_matching_tag(tags, "musllinux", "_aarch64"))
                    } else if label == "macos-arm64" {
                        has_matching_tag(tags, "macosx", "_arm64")
                    } else {
                        false
                    }
                } else {
                    false
                },
                Option.None {} => false,
            }
        },
    }
}

fn filter_strs(xs: List[Str], pred: Str -> Bool) -> List[Str] {
    text.reverse[Str](List.fold_left[Str, List[Str]]((acc, x) => if pred(x) { text.push[Str](x, acc) } else { acc }, [], xs))
}

pub fn expected_python_assets(names: List[Str], pep440: Str) -> text.Result[List[ExpectedPythonAsset]] {
    let prefix = text.cat2("spore_lang-", pep440);
    let wheel_prefix = text.cat2(prefix, "-");
    let step_label = (collected: List[ExpectedPythonAsset], label: Str) => {
        let matches = filter_strs(names, n => text.both(text.starts_with(n, wheel_prefix), matches_wheel_platform(n, label)));
        let already = (name: Str) => List.fold_left[ExpectedPythonAsset, Bool]((f, e) => text.either(f, e.asset == name), false, collected);
        match matches {
            List.Item { value: let chosen, rest: List.Empty {} } =>
                if already(chosen) {
                    text.err[List[ExpectedPythonAsset]](text.concat(["Expected one distinct wheel for ", label, " (", pep440, "), duplicate match '", chosen, "'"]))
                } else {
                    text.ok[List[ExpectedPythonAsset]](text.push[ExpectedPythonAsset](ExpectedPythonAsset { asset: chosen, kind: "wheel", platform: label }, collected))
                },
            _ => text.err[List[ExpectedPythonAsset]](text.concat(["Expected one distinct wheel for ", label, " (", pep440, "), found ", text.int_to_str(text.length[Str](matches))])),
        }
    };
    text.bind[List[ExpectedPythonAsset], List[ExpectedPythonAsset], Pure](
        text.try_fold[Str, List[ExpectedPythonAsset], Pure](step_label, [], wheel_platform_labels()),
        wheels_rev => {
            let sdist = text.cat2(prefix, ".tar.gz");
            if text.not(text.contains_str(names, sdist)) {
                text.err[List[ExpectedPythonAsset]](text.cat3("Missing sdist '", sdist, "'"))
            } else {
                text.ok[List[ExpectedPythonAsset]](
                    text.reverse[ExpectedPythonAsset](
                        text.push[ExpectedPythonAsset](ExpectedPythonAsset { asset: sdist, kind: "sdist", platform: "" }, wheels_rev)
                    )
                )
            }
        }
    )
}

fn split_checksum_scalars(xs: List[Scalar], count: Int, hex_rev: List[Scalar]) -> Option[ChecksumEntry] {
    if count < 64 {
        match xs {
            List.Item { value: let c, rest: let tail } =>
                if text.is_lower_hex_code(Scalar.to_int(c)) {
                    split_checksum_scalars(tail, count + 1, text.push[Scalar](c, hex_rev))
                } else {
                    Option[ChecksumEntry].None {}
                },
            List.Empty {} => Option[ChecksumEntry].None {},
        }
    } else {
        match xs {
            List.Item { value: let sp1, rest: List.Item { value: let sp2, rest: let name_s } } =>
                if Scalar.to_int(sp1) == 32, Scalar.to_int(sp2) == 32, text.not(text.is_empty[Scalar](name_s)) {
                    Option[ChecksumEntry].Some {
                        value: ChecksumEntry {
                            name: Str.from_scalars(name_s),
                            digest: Str.from_scalars(text.reverse[Scalar](hex_rev)),
                        },
                    }
                } else {
                    Option[ChecksumEntry].None {}
                },
            _ => Option[ChecksumEntry].None {},
        }
    }
}

fn lookup_checksum(entries: List[ChecksumEntry], name: Str) -> Option[Str] {
    List.fold_left[ChecksumEntry, Option[Str]](
        (found, e) => if e.name == name { Option[Str].Some { value: e.digest } } else { found },
        Option[Str].None {},
        entries
    )
}

pub fn parse_checksums(content: Str) -> text.Result[List[ChecksumEntry]] {
    let step = (entries_rev: List[ChecksumEntry], line: Str) =>
        if line == "" {
            text.ok[List[ChecksumEntry]](entries_rev)
        } else {
            match split_checksum_scalars(Str.scalars(line), 0, []) {
                Option.None {} => text.err[List[ChecksumEntry]](text.cat3("Invalid SHA256SUMS line: '", line, "'")),
                Option.Some { value: let entry } => match lookup_checksum(entries_rev, entry.name) {
                    Option.Some { ... } => text.err[List[ChecksumEntry]](text.cat3("Duplicate SHA256SUMS entry for '", entry.name, "'")),
                    Option.None {} => text.ok[List[ChecksumEntry]](text.push[ChecksumEntry](entry, entries_rev)),
                },
            }
        };
    text.map_ok[List[ChecksumEntry], List[ChecksumEntry]](
        text.try_fold[Str, List[ChecksumEntry], Pure](step, [], text.split_lines_preserve(content)),
        text.reverse[ChecksumEntry]
    )
}

fn req_str(ms: List[json.Member], key: Str) -> text.Result[Str] {
    match json.object_get(ms, key) {
        Option.Some { value: json.Value.Text { value: let s } } => text.ok[Str](s),
        _ => text.err[Str](text.cat3("Missing or non-string manifest field '", key, "'")),
    }
}

fn req_int(ms: List[json.Member], key: Str) -> text.Result[Int] {
    match json.object_get(ms, key) {
        Option.Some { value: json.Value.Integer { value: let n } } => text.ok[Int](n),
        _ => text.err[Int](text.cat3("Missing or non-integer manifest field '", key, "'")),
    }
}

fn req_bool(ms: List[json.Member], key: Str) -> text.Result[Bool] {
    match json.object_get(ms, key) {
        Option.Some { value: json.Value.Flag { value: let b } } => text.ok[Bool](b),
        _ => text.err[Bool](text.cat3("Missing or non-boolean manifest field '", key, "'")),
    }
}

fn req_array(ms: List[json.Member], key: Str) -> text.Result[List[json.Value]] {
    match json.object_get(ms, key) {
        Option.Some { value: json.Value.Array { items: let xs } } => text.ok[List[json.Value]](xs),
        _ => text.err[List[json.Value]](text.cat3("Missing or non-array manifest field '", key, "'")),
    }
}

fn req_object(val: json.Value, label: Str) -> text.Result[List[json.Member]] {
    match val {
        json.Value.Object { members: let ms } => text.ok[List[json.Member]](ms),
        _ => text.err[List[json.Member]](text.cat2(label, " must be a JSON object")),
    }
}

fn parse_asset_ref(ms: List[json.Member]) -> text.Result[AssetRef] {
    text.bind[Str, AssetRef, Pure](
        req_str(ms, "asset"),
        asset => text.bind[Int, AssetRef, Pure](
            req_int(ms, "size"),
            size => text.map_ok[Str, AssetRef](
                req_str(ms, "sha256"),
                sha => AssetRef { asset: asset, size: size, sha256: sha }
            )
        )
    )
}

fn parse_native_entry(val: json.Value) -> text.Result[NativeEntry] {
    text.bind[List[json.Member], NativeEntry, Pure](
        req_object(val, "Manifest native entry"),
        ms => text.bind[Str, NativeEntry, Pure](
            req_str(ms, "target"),
            target => text.map_ok[AssetRef, NativeEntry](
                parse_asset_ref(ms),
                file => NativeEntry { target: target, file: file }
            )
        )
    )
}

fn parse_python_entry(val: json.Value) -> text.Result[PythonEntry] {
    text.bind[List[json.Member], PythonEntry, Pure](
        req_object(val, "Manifest python entry"),
        ms => text.bind[Str, PythonEntry, Pure](
            req_str(ms, "kind"),
            kind => {
                let plat_res = match json.object_get(ms, "platform") {
                    Option.None {} => text.ok[Option[Str]](Option[Str].None {}),
                    Option.Some { value: json.Value.Null {} } => text.ok[Option[Str]](Option[Str].None {}),
                    Option.Some { value: json.Value.Text { value: let p } } => text.ok[Option[Str]](Option[Str].Some { value: p }),
                    _ => text.err[Option[Str]]("Manifest python entry platform must be a string"),
                };
                text.bind[Option[Str], PythonEntry, Pure](
                    plat_res,
                    platform => text.map_ok[AssetRef, PythonEntry](
                        parse_asset_ref(ms),
                        file => PythonEntry { kind: kind, platform: platform, file: file }
                    )
                )
            }
        )
    )
}

fn parse_list[A: Type](items: List[json.Value], parser: json.Value -> text.Result[A]) -> text.Result[List[A]] {
    text.map_ok[List[A], List[A]](
        text.try_fold[json.Value, List[A], Pure](
            (acc, item) => text.map_ok[A, List[A]](parser(item), v => text.push[A](v, acc)),
            [],
            items
        ),
        text.reverse[A]
    )
}

fn parse_manifest(raw_json: Str) -> text.Result[Manifest] {
    text.bind[json.Value, Manifest, Pure](
        json.parse(raw_json),
        val => text.bind[List[json.Member], Manifest, Pure](
            req_object(val, "release-manifest.json"),
            ms => text.bind[Int, Manifest, Pure](
                req_int(ms, "schemaVersion"),
                sv => if text.not(sv == 1) {
                    text.err[Manifest](text.cat2("Unsupported manifest schemaVersion: ", text.int_to_str(sv)))
                } else {
                    text.bind[Str, Manifest, Pure](req_str(ms, "repository"), repository =>
                        text.bind[Str, Manifest, Pure](req_str(ms, "version"), version =>
                            text.bind[Str, Manifest, Pure](req_str(ms, "pep440Version"), pep440 =>
                                text.bind[Str, Manifest, Pure](req_str(ms, "tag"), tag =>
                                    text.bind[Bool, Manifest, Pure](req_bool(ms, "prerelease"), prerelease =>
                                        text.bind[Str, Manifest, Pure](req_str(ms, "gitSha"), git_sha =>
                                            text.bind[List[json.Value], Manifest, Pure](req_array(ms, "native"), n_vals =>
                                                text.bind[List[NativeEntry], Manifest, Pure](parse_list[NativeEntry](n_vals, parse_native_entry), native =>
                                                    text.bind[List[json.Value], Manifest, Pure](req_array(ms, "python"), p_vals =>
                                                        text.bind[List[PythonEntry], Manifest, Pure](parse_list[PythonEntry](p_vals, parse_python_entry), python =>
                                                            match json.object_get(ms, "installer") {
                                                                Option.None {} => text.err[Manifest]("Missing manifest field 'installer'"),
                                                                Option.Some { value: let inst_val } => text.bind[List[json.Member], Manifest, Pure](
                                                                    req_object(inst_val, "Manifest installer"),
                                                                    ims => text.map_ok[AssetRef, Manifest](
                                                                        parse_asset_ref(ims),
                                                                        installer => Manifest {
                                                                            repository: repository,
                                                                            version: version,
                                                                            pep440_version: pep440,
                                                                            tag: tag,
                                                                            prerelease: prerelease,
                                                                            git_sha: git_sha,
                                                                            native: native,
                                                                            python: python,
                                                                            installer: installer,
                                                                        }
                                                                    )
                                                                ),
                    }))))))))))
                }
            )
        )
    )
}

fn pop_expected_python(
    xs: List[ExpectedPythonAsset],
    asset: Str,
    seen_rev: List[ExpectedPythonAsset]
) -> Option[(: ExpectedPythonAsset, : List[ExpectedPythonAsset])] {
    match xs {
        List.Empty {} => Option[(: ExpectedPythonAsset, : List[ExpectedPythonAsset])].None {},
        List.Item { value: let item, rest: let tail } =>
            if item.asset == asset {
                Option[(: ExpectedPythonAsset, : List[ExpectedPythonAsset])].Some {
                    value: (item, List.append[ExpectedPythonAsset](text.reverse[ExpectedPythonAsset](seen_rev), tail)),
                }
            } else {
                pop_expected_python(tail, asset, text.push[ExpectedPythonAsset](item, seen_rev))
            },
    }
}

fn verify_python_matrix(entries: List[PythonEntry], pep440: Str) -> text.Result[Unit] {
    let names = List.map[PythonEntry, Str](e => e.file.asset, entries);
    text.bind[List[ExpectedPythonAsset], Unit, Pure](
        expected_python_assets(names, pep440),
        expected => text.bind[List[ExpectedPythonAsset], Unit, Pure](
            text.try_fold[PythonEntry, List[ExpectedPythonAsset], Pure](
                (rem, entry) => match pop_expected_python(rem, entry.file.asset, []) {
                    Option.None {} => text.err[List[ExpectedPythonAsset]](
                        text.cat3("Unexpected Python asset or platform: '", entry.file.asset, "'")
                    ),
                    Option.Some { value: let pair } => {
                        let exp = pair.0;
                        let plat_ok = if exp.kind == "wheel" {
                            match entry.platform {
                                Option.Some { value: let p } => p == exp.platform,
                                Option.None {} => false,
                            }
                        } else {
                            match entry.platform {
                                Option.None {} => true,
                                Option.Some { ... } => false,
                            }
                        };
                        if entry.kind == exp.kind, plat_ok {
                            text.ok[List[ExpectedPythonAsset]](pair.1)
                        } else {
                            text.err[List[ExpectedPythonAsset]](
                                text.cat3("Unexpected Python asset or platform: '", entry.file.asset, "'")
                            )
                        }
                    },
                },
                expected,
                entries
            ),
            leftover => if text.is_empty[ExpectedPythonAsset](leftover) {
                text.ok[Unit](())
            } else {
                text.err[Unit]("Manifest Python matrix is incomplete")
            }
        )
    )
}

fn verify_installer_pins(installer_text: Str, version: Str, expected_tag: Str, native: List[NativeEntry]) -> text.Result[Unit] {
    if text.not(text.both(
        text.contains(installer_text, text.cat3("VERSION='", version, "'")),
        text.contains(installer_text, text.cat3("TAG='", expected_tag, "'"))
    )) {
        text.err[Unit]("install.sh does not pin the exact release version/tag")
    } else {
        text.try_fold[NativeEntry, Unit, Pure](
            (_, entry) => if text.both(
                text.contains(installer_text, text.cat3("ASSET='", entry.file.asset, "'")),
                text.contains(installer_text, text.cat3("SHA256='", entry.file.sha256, "'"))
            ) {
                text.ok[Unit](())
            } else {
                text.err[Unit](text.cat3("install.sh does not pin ", entry.file.asset, " and its SHA-256"))
            },
            (),
            native
        )
    }
}

fn verify_manifest_header(m: Manifest, opts: Options) -> text.Result[SemVerInfo] {
    text.bind[SemVerInfo, SemVerInfo, Pure](
        semver_to_pep440(m.version),
        sv => if text.not(m.pep440_version == sv.pep440) {
            text.err[SemVerInfo](text.concat(["Manifest pep440Version '", m.pep440_version, "' != '", sv.pep440, "'"]))
        } else if text.either(text.not(m.tag == opts.expected_tag), text.not(opts.expected_tag == text.cat2("v", m.version))) {
            text.err[SemVerInfo](text.concat(["Manifest tag '", m.tag, "' does not match expected '", opts.expected_tag, "'"]))
        } else if text.not(if m.prerelease { sv.prerelease } else { text.not(sv.prerelease) }) {
            text.err[SemVerInfo]("Manifest prerelease flag disagrees with version")
        } else if text.both(text.not(opts.expected_commit == ""), text.not(m.git_sha == opts.expected_commit)) {
            text.err[SemVerInfo](text.concat(["Manifest gitSha '", m.git_sha, "' != expected '", opts.expected_commit, "'"]))
        } else if text.both(text.not(opts.expected_repo == ""), text.not(m.repository == opts.expected_repo)) {
            text.err[SemVerInfo](text.concat(["Manifest repository '", m.repository, "' != expected '", opts.expected_repo, "'"]))
        } else {
            text.ok[SemVerInfo](sv)
        }
    )
}

fn verify_native_metadata(version: Str, native: List[NativeEntry]) -> text.Result[Unit] {
    if text.not(text.str_list_eq(List.map[NativeEntry, Str](e => e.target, native), native_targets())) {
        text.err[Unit]("Manifest native targets do not match expected target matrix")
    } else {
        text.try_fold[NativeEntry, Unit, Pure](
            (_, entry) => {
                let expected = native_archive_name(version, entry.target);
                if entry.file.asset == expected {
                    text.ok[Unit](())
                } else {
                    text.err[Unit](text.concat(["Unexpected native asset '", entry.file.asset, "', expected '", expected, "'"]))
                }
            },
            (),
            native
        )
    }
}

fn verify_dist_file(dist_dir: Str, file: AssetRef) ~> text.Result[Unit] {
    match mycelium.stat_dist_file(dist_dir, file.asset) {
        mycelium.FileStat.Missing {} => text.err[Unit](text.cat3("Missing artifact ", dist_dir, text.cat2("/", file.asset))),
        mycelium.FileStat.Err { message: let msg } => text.err[Unit](msg),
        mycelium.FileStat.Ok { size: let size_str, sha256: let actual_sha } => match text.parse_nonneg_int(size_str) {
            Option.None {} => text.err[Unit](text.cat2("Invalid file size for ", file.asset)),
            Option.Some { value: let actual_size } =>
                if text.either(actual_size <= 0, text.not(actual_size == file.size)) {
                    text.err[Unit](text.concat(["Size mismatch for ", file.asset, ": ", text.int_to_str(actual_size), " != ", text.int_to_str(file.size)]))
                } else if text.not(actual_sha == file.sha256) {
                    text.err[Unit](text.concat(["SHA-256 mismatch for ", file.asset, ": ", actual_sha, " != ", file.sha256]))
                } else {
                    text.ok[Unit](())
                },
        },
    }
}

fn read_dist(dist_dir: Str, filename: Str) ~> text.Result[Str] {
    match mycelium.read_dist_text(dist_dir, filename) {
        mycelium.TextReply.Ok { value: let content } => text.ok[Str](content),
        mycelium.TextReply.Missing {} => text.err[Str](text.concat(["Missing release file: ", dist_dir, "/", filename])),
        mycelium.TextReply.Err { message: let msg } => text.err[Str](msg),
    }
}

fn verify_local_release(opts: Options) ~> text.Result[Str] {
    text.bind[Str, Str, Runtime](read_dist(opts.dist_dir, "release-manifest.json"), manifest_text =>
        text.bind[Str, Str, Runtime](read_dist(opts.dist_dir, "SHA256SUMS"), sums_text =>
            text.bind[Str, Str, Runtime](read_dist(opts.dist_dir, "install.sh"), installer_text =>
                text.bind[Manifest, Str, Runtime](parse_manifest(manifest_text), m =>
                    text.bind[SemVerInfo, Str, Runtime](verify_manifest_header(m, opts), sv =>
                        text.bind[Unit, Str, Runtime](verify_native_metadata(m.version, m.native), _ =>
                            text.bind[Unit, Str, Runtime](verify_python_matrix(m.python, sv.pep440), _ =>
                                if text.not(m.installer.asset == "install.sh") {
                                    text.err[Str](text.cat3("Unexpected installer asset '", m.installer.asset, "'"))
                                } else {
                                    let all_refs = List.append[AssetRef](
                                        List.map[NativeEntry, AssetRef](e => e.file, m.native),
                                        List.append[AssetRef](List.map[PythonEntry, AssetRef](e => e.file, m.python), [m.installer])
                                    );
                                    text.bind[Unit, Str, Runtime](
                                        text.try_fold[AssetRef, Unit, Runtime]((_, r) => verify_dist_file(opts.dist_dir, r), (), all_refs),
                                        _ => text.bind[Unit, Str, Runtime](
                                            verify_installer_pins(installer_text, m.version, opts.expected_tag, m.native),
                                            _ => text.bind[List[ChecksumEntry], Str, Runtime](
                                                parse_checksums(sums_text),
                                                checksums => match mycelium.list_dist_files(opts.dist_dir) {
                                                    mycelium.ListReply.Ok { items: let dist_files } => {
                                                        let actual_files = text.sort_strs(filter_strs(dist_files, f => text.not(f == "SHA256SUMS")));
                                                        let sum_names = text.sort_strs(List.map[ChecksumEntry, Str](e => e.name, checksums));
                                                        let expected_assets = text.sort_strs(
                                                            List.append[Str](List.map[AssetRef, Str](r => r.asset, all_refs), ["release-manifest.json"])
                                                        );
                                                        if text.not(text.str_list_eq(sum_names, actual_files)) {
                                                            text.err[Str](text.concat(["SHA256SUMS file list mismatch: [", text.join(", ", sum_names), "] != [", text.join(", ", actual_files), "]"]))
                                                        } else if text.not(text.str_list_eq(actual_files, expected_assets)) {
                                                            text.err[Str](text.concat(["Unexpected files in release directory: [", text.join(", ", actual_files), "] != [", text.join(", ", expected_assets), "]"]))
                                                        } else {
                                                            text.bind[Unit, Str, Runtime](
                                                                text.try_fold[Str, Unit, Runtime](
                                                                    (_, name) => match lookup_checksum(checksums, name) {
                                                                        Option.None {} => text.err[Unit](text.cat2("Missing SHA256SUMS entry for ", name)),
                                                                        Option.Some { value: let expected_sha } => match mycelium.stat_dist_file(opts.dist_dir, name) {
                                                                            mycelium.FileStat.Ok { sha256: let actual_sha, ... } =>
                                                                                if actual_sha == expected_sha { text.ok[Unit](()) }
                                                                            else { text.err[Unit](text.concat(["SHA256SUMS mismatch for ", name, ": ", expected_sha, " != ", actual_sha])) },
                                                                            mycelium.FileStat.Missing {} => text.err[Unit](text.cat2("Missing release file: ", name)),
                                                                            mycelium.FileStat.Err { message: let msg } => text.err[Unit](msg),
                                                                        },
                                                                    },
                                                                    (),
                                                                    actual_files
                                                                ),
                                                                _ => {
                                                                    let count = text.length[AssetRef](all_refs) + 1;
                                                                    text.ok[Str](
                                                                        text.concat([
                                                                            "{\"tag\":\"",
                                                                            m.tag,
                                                                            "\",\"version\":\"",
                                                                            m.version,
                                                                            "\",\"pep440Version\":\"",
                                                                            sv.pep440,
                                                                            "\",\"assets\":",
                                                                            text.int_to_str(count),
                                                                            "}",
                                                                        ])
                                                                    )
                                                                }
                                                            )
                                                        }
                                                    },
                                                    mycelium.ListReply.Missing {} => text.err[Str](text.cat2("Missing release directory: ", opts.dist_dir)),
                                                    mycelium.ListReply.Err { message: let msg } => text.err[Str](msg),
                                                }
                                            )
                                        )
                                    )
    })))))))
}

pub fn run(opts: Options) ~> mycelium.Exit {
    match verify_local_release(opts) {
        text.Result.Ok { value: let summary } => {
            mycelium.println_out(summary);
            mycelium.Exit.Success {}
        },
        text.Result.Err { reason: let reason } => {
            mycelium.println_err(text.cat2("error: ", reason));
            mycelium.Exit.Failure {}
        },
    }
}

fn test_semver_to_pep440() -> Bool {
    let ok_case = (v: Str, exp_p: Str, exp_pre: Bool) => match semver_to_pep440(v) {
        text.Result.Ok { value: let sv } => {
            let pre_match = if sv.prerelease { exp_pre } else { text.not(exp_pre) };
            text.both(sv.pep440 == exp_p, pre_match)
        },
        text.Result.Err { ... } => false,
    };
    let bad_case = (v: Str) => match semver_to_pep440(v) {
        text.Result.Err { ... } => true,
        text.Result.Ok { ... } => false,
    };
    if ok_case("1.2.3", "1.2.3", false),
    ok_case("0.0.1-alpha.6", "0.0.1a6", true),
    ok_case("2.0.0-rc.0", "2.0.0rc0", true),
    bad_case("01.2.3"),
    bad_case("1.2.3-dev.1") {
        true
    } else {
        false
    }
}

fn test_wheel_platform_matching() -> Bool {
    let x86 = "spore_lang-1.2.3-py3-none-manylinux_2_17_x86_64.musllinux_1_1_x86_64.whl";
    let only_many = "spore_lang-1.2.3-py3-none-manylinux_2_17_x86_64.whl";
    let arm_linux = "spore_lang-1.2.3-py3-none-manylinux_2_17_aarch64.musllinux_1_1_aarch64.whl";
    let mac = "spore_lang-1.2.3-py3-none-macosx_11_0_arm64.whl";
    if matches_wheel_platform(x86, "linux-x86_64"),
    text.not(matches_wheel_platform(only_many, "linux-x86_64")),
    matches_wheel_platform(arm_linux, "linux-aarch64"),
    matches_wheel_platform(mac, "macos-arm64"),
    text.not(matches_wheel_platform(arm_linux, "macos-arm64")) {
        true
    } else {
        false
    }
}

fn test_parse_checksums_validation() -> Bool {
    let sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let good_ok = match parse_checksums(text.concat([sha, "  install.sh\n", sha, "  release-manifest.json\n"])) {
        text.Result.Ok { value: let xs } => text.length[ChecksumEntry](xs) == 2,
        text.Result.Err { ... } => false,
    };
    let is_err = (s: Str) => match parse_checksums(s) {
        text.Result.Err { ... } => true,
        text.Result.Ok { ... } => false,
    };
    if good_ok,
    is_err(text.concat([sha, "  install.sh\n", sha, "  install.sh\n"])),
    is_err(text.cat2(sha, " install.sh\n")) {
        true
    } else {
        false
    }
}
