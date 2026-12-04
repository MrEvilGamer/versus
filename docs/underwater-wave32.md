# Underwater transmission on wave32 hosts

Contributed by JokerAttack (foxhound PR #16); related report:
[victory-fork #1368](https://github.com/fxceless/victory-fork/issues/1368).

Under water the lit targets were dark (almost black apart from the interface and
isolated highlights) on NVIDIA cards, whose waves have 32 lanes. Two of the four
volumetric transmission compute programs were refused, so their dispatches were
dropped:

| Program | pre.4 on wave32 | With the fix |
|---|---|---|
| first | valid pipeline | identical translation |
| second | valid pipeline | identical translation |
| third | refused although its digest was allowlisted | valid pipeline |
| fourth | refused, not allowlisted | valid pipeline |

Both refused programs have one console wave per thread group and share LDS
across the two host waves. A per-host-wave loop retry that still produced
wave64 code cleared the block locations where the halves need to meet, so the
wave-wide fallback found nothing to widen. The retry is now accepted only when
it fits the host's wave (`emit_program`), which keeps those locations for
`widen`. The fallback stays scoped by digest; the fourth program's digest is
from trustno1-coder/VIctory-NVIDIA#101. `VICTORY_WAVE_WIDE=0` still turns it
off.

## Applying the fix to a title profile

The four volumetric compute programs have 64 threads per group. A profile
maintainer can enable the existing wave32 translation for each one by adding a
`[[shader]]` entry with `role = "scene_kernel_64"` and its 32-hex-digit
container `digest`. The 16-hex-digit shader hash printed by the run identifies
a different field. The [tested profile entries](https://github.com/MrEvilGamer/versus/pull/8)
are in the pull request description.

Use `victory title-profile status <executable>` with the launcher's environment
to locate the selected profile. Back it up, add any missing entries and restart
the game. Leave `VICTORY_WAVE_WIDE` unset so the translator uses the profile's
per-program selection. The profile translation key changes automatically.

## RT-off whiteout on an RTX 4060 Ti

With the previous profile all four programs failed wave32 translation. With
the four entries present all four compiled, and the player confirmed the
underwater whiteout cleared with the BVH builder disabled.

To check a profile change offline, set `VICTORY_TITLE_EXE` to the game
executable, `VICTORY_TITLE_PROFILE_DIR` to the profile folder and
`VICTORY_HOST_MAX_WAVE=32`. Run
`victory translate <kernels> --list --pipelines --validate --jobs 1` on the
four original containers with each profile. Check the counts for compute DXIL
emission, validation and pipeline creation. In game, repeat the dive with
the same lighting settings.

## Verification (contributor, RTX 4090)

`victory translate <kernels> --list --pipelines --validate --jobs 1` with
`VICTORY_HOST_MAX_WAVE=32` emitted, validated and created all four compute
pipelines (two on pre.4). In the game the fixed build recorded the submerged
dispatch and its temporal follow-up; its transmission outputs and the lit HDR
target held lighting, exposure stayed finite, and bloom ran without flooding
the frame. Shader tests: 289 passed, 4 ignored.

## Visibility, opaque tiling and heap relocation

The same profile also lacked entries for three other compute passes. Visibility
and opaque tile generation use `scene_kernel_64`. Heap relocation uses
`wave_wide`. Copy the three entries under **Follow-up profile fixes** in
[PR #8](https://github.com/MrEvilGamer/versus/pull/8) into the active external
profile and restart the game. Updating the checkout alone leaves an existing
external profile as it was.

With those entries, all three shaders passed DXIL validation and created D3D12
pipelines. The installed runtime compiled them alongside the four water shaders.
In-game effects of the three additional passes still need verification.

## Follow-up compute shader verification

The external profile uses `independent_lds_reservation` for programs that can
reserve output slots independently on each host wave. For programs with a
native no-trace branch, `no_bvh_trace` selects that branch when the BVH
builder is off. See the [title profile format](title-profile-format.md) for
the role and code-patch fields.

With the updated runtime and external profile, all 33 shaders in the repair
set emitted DXIL, passed validation and created D3D12 compute pipelines on
a wave32 host with the BVH builder off. With the builder on, the four last
repaired variants emitted the same DXIL as before. The underwater fix was
also confirmed in game. The other checks measured shader and pipeline creation.
