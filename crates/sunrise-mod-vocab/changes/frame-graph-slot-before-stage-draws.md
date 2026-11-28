`FrameGraphSlot::AfterStage(stage)` now executes after vanilla's passes for `stage` and before that
stage's `render_level_stage` mod draws on both plain and shader-pack routes (covering
`AfterOpaqueBlocks`, `AfterOpaqueFeatures`, `AfterTranslucentFeatures`, `AfterTranslucentBlocks`,
`AfterTranslucentParticles`, `AfterWeather`, and `AfterLevel`).

Mods can schedule offscreen or compute passes with `after_stage(stage)` in `frame_graph_setup` and
composite their outputs (including `gl_FragDepth`) into the main colour and depth targets through a
single `render_level_stage(stage)` draw — including at `AfterOpaqueBlocks` before entities and at
`AfterOpaqueFeatures` before `OitTranslucent` (#6483). Hook and type signatures are unchanged.
