//! Replacement programs whose non-opaque candidate walks hung an NVIDIA GPU (DXGI_ERROR_DEVICE_HUNG, #486)
//! have a second build with `LARP_OPAQUE_RAYS` defined (`apps/larp/build.rs`, into `nvidia-opaque/`), which
//! the layer takes on an NVIDIA adapter (`larp_gpu::shader_replace`). In it every ray is traced with all
//! geometry opaque: no triangle candidate comes back to the program, so its candidate loop does not run.
//! Without it the flags are the program's own. A replacement made again from a translation would lose this.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const FORCED_OPAQUE: [&str; 11] = [
    "17829ac71aab4e8d",
    "3592426e3e9142d8",
    "36f04a4ed0ad1d9b",
    "41d9434155880e8a",
    "6d7fe7745ab9c6d8",
    "9ac4b1d124bf5473",
    "a1b20bc47e3c9597",
    "afeea48bbb9913ad",
    "b58eb3ca6ee46427",
    "e8c962358d862e3f",
    "f22a76fcb967ee59",
];

/// What each listed source has before its first ray query: with `LARP_OPAQUE_RAYS`, `OPAQUE_RAYS` (a
/// template's flags) and `force_opaque` (a call's) set `RAY_FLAG_FORCE_OPAQUE` and clear
/// `RAY_FLAG_FORCE_NON_OPAQUE`; without it they leave the flags as they are.
const GATE: [&str; 7] = [
    "#ifdef LARP_OPAQUE_RAYS",
    "#define OPAQUE_RAYS(f) (((f) & ~2u) | 1u)",
    "uint force_opaque(uint f) { return OPAQUE_RAYS(f); }",
    "#else",
    "#define OPAQUE_RAYS(f) (f)",
    "#define force_opaque(f) (f)",
    "#endif",
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn source(hash: &str) -> String {
    let path = repo()
        .join("shaders/replace")
        .join(format!("{hash}.compute.hlsl"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn listed() -> BTreeSet<String> {
    FORCED_OPAQUE.iter().map(|h| (*h).to_owned()).collect()
}

/// The flags that decide how a ray sees opacity: at most one of them may be set (DXR "Ray flags").
const OPACITY: [&str; 4] = [
    "RAY_FLAG_FORCE_OPAQUE",
    "RAY_FLAG_FORCE_NON_OPAQUE",
    "RAY_FLAG_CULL_OPAQUE",
    "RAY_FLAG_CULL_NON_OPAQUE",
];

fn opacity_flags(flags: &str) -> Vec<&'static str> {
    let names: Vec<&str> = flags
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .collect();
    OPACITY.into_iter().filter(|f| names.contains(f)).collect()
}

/// Flags given to `gate` (`OPAQUE_RAYS(` or `force_opaque(`) may only hold `FORCE_NON_OPAQUE` of the
/// opacity flags, which it clears; flags not given to it may only skip non-opaque geometry already.
fn check(hash: &str, what: &str, flags: &str, gate: &str) {
    if let Some(inner) = flags.strip_prefix(gate) {
        assert!(
            opacity_flags(inner)
                .iter()
                .all(|f| *f == "RAY_FLAG_FORCE_NON_OPAQUE"),
            "{hash}: {what} {flags} combines exclusive flags"
        );
    } else {
        assert_eq!(
            opacity_flags(flags),
            ["RAY_FLAG_CULL_NON_OPAQUE"],
            "{hash}: {what} {flags} is not forced opaque with LARP_OPAQUE_RAYS"
        );
    }
}

#[test]
fn listed_replacements_trace_only_opaque_geometry_when_built_with_larp_opaque_rays() {
    for hash in FORCED_OPAQUE {
        let text = source(hash);
        let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
        let at = lines
            .iter()
            .position(|l| *l == GATE[0])
            .unwrap_or_else(|| panic!("{hash}: no {}", GATE[0]));
        assert_eq!(
            lines[at..].get(..GATE.len()),
            Some(&GATE[..]),
            "{hash}: the LARP_OPAQUE_RAYS block"
        );
        assert!(
            text.find(GATE[0]) < text.find("RayQuery<"),
            "{hash}: the LARP_OPAQUE_RAYS block comes after a ray query"
        );
        let mut queries = 0;
        for (at, open) in text.match_indices("RayQuery<") {
            let rest = &text[at + open.len()..];
            let flags = &rest[..rest.find('>').expect("RayQuery template closes")];
            check(hash, "RayQuery<>", flags, "OPAQUE_RAYS(");
            queries += 1;
        }
        let mut traces = 0;
        for (at, open) in text.match_indices(".TraceRayInline(") {
            let rest = &text[at + open.len()..];
            let call = &rest[..rest.find(';').expect("TraceRayInline statement ends")];
            let flags = call.split(',').nth(1).expect("TraceRayInline flags").trim();
            check(hash, "TraceRayInline flags", flags, "force_opaque(");
            traces += 1;
        }
        assert!(queries > 0 && traces > 0, "{hash}: no ray query");
    }
}

#[test]
fn only_the_listed_sources_are_built_with_larp_opaque_rays() {
    let dir = repo().join("shaders/replace");
    let marked: BTreeSet<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "hlsl"))
        .filter(|p| {
            let text =
                std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            text.lines().any(|l| l.trim_start().starts_with(GATE[0]))
        })
        .filter_map(|p| Some(p.file_name()?.to_str()?.split('.').next()?.to_owned()))
        .collect();
    assert_eq!(marked, listed());
}

#[test]
fn the_build_writes_an_nvidia_opaque_build_of_each_listed_program_and_of_no_other() {
    let out = repo().join("target/shader-replace/nvidia-opaque");
    for dir in [out.clone(), out.join("heap-2097152")] {
        let built: BTreeSet<String> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .flatten()
            .filter(|e| e.path().is_file())
            .filter_map(|e| {
                e.file_name()
                    .to_str()?
                    .strip_suffix(".compute.dxil")
                    .map(str::to_owned)
            })
            .collect();
        assert_eq!(built, listed(), "{}", dir.display());
    }
}
