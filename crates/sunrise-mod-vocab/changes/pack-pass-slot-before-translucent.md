# `PackPassSlot::BeforeTranslucentGbuffers`

Adds `PackPassSlot::BeforeTranslucentGbuffers` to `sunrise-mod-vocab` so
shader-pack-bound translucent mod passes (such as Distant Horizons `dh_water`)
can run after `deferred*` and before vanilla translucent gbuffers
(`gbuffers_water`), matching Iris + Distant Horizons's translucent pass order
where `depthtex0` holds only opaque vanilla terrain when `dh_water` runs.
