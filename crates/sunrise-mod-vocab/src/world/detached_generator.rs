use crate::world::chunk_snapshot::ChunkSnapshot;
use crate::{BiomeKey, BlockState};
use std::fmt;
use std::sync::Arc;

/// Generation stage requested from [`DetachedChunkGenerator::generate_chunk`].
///
/// Follows vanilla 26.3's `net.minecraft.world.level.chunk.status.ChunkStatus` progression
/// (`BIOMES -> TERRAIN -> FEATURES -> INITIALIZE_LIGHT -> LIGHT -> SPAWN -> FULL`), exposing the
/// three sub-phases of `ChunkStatus.TERRAIN` ([`Self::Noise`], [`Self::Surface`], and
/// [`Self::Carvers`]) so callers can stop before surface painting or cave carving when they only
/// need coarse terrain.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, sunrise_mod_api_macros::Wire,
)]
#[non_exhaustive]
pub enum GenerationStage {
    /// `ChunkStatus.BIOMES`: biome layout only (3D quart biomes, no terrain blocks).
    /// Deterministic and bit-exact with live worldgen. `has_light() == false`.
    Biomes,
    /// First sub-phase of `ChunkStatus.TERRAIN`: noise terrain and aquifers (default
    /// stone/fluid/air; flat layers for superflat), before surface rules or carvers.
    /// Deterministic and bit-exact with live worldgen. `has_light() == false`.
    Noise,
    /// Second sub-phase of `ChunkStatus.TERRAIN`: noise plus surface rules (grass, sand, snow,
    /// badlands strata, bedrock), before cave/ravine carvers.
    /// Deterministic and bit-exact with live worldgen. `has_light() == false`.
    Surface,
    /// Complete `ChunkStatus.TERRAIN`: surface plus caves and ravines.
    /// Deterministic and bit-exact with live worldgen. `has_light() == false`.
    Carvers,
    /// `ChunkStatus.FEATURES`: decorated as vanilla would (trees, lakes, ores, structures) over a
    /// 3x3 detached scratch neighbourhood. Not guaranteed identical to the saved world (cross-chunk
    /// placements from neighbours' decoration passes and generation order are not replicated).
    /// `has_light() == false`.
    Features,
    /// `ChunkStatus.LIGHT`: [`Self::Features`] followed by the engine's real light engine over the
    /// detached 3x3 neighbourhood. Produces real sky and block light (`has_light() == true`). Not
    /// guaranteed identical to the saved world for the same reasons as [`Self::Features`].
    Light,
}

/// Why a detached generation or surface sample call failed.
// no wire: returned only to the caller of the in-process DetachedChunkGenerator.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GenerationError {
    /// Level closed, client side, or dimension has no detached generator.
    Unavailable,
    /// Out-of-bounds chunk or column coordinate (`!ChunkPos.isValid`).
    InvalidPos,
    /// Generator returned an error or panicked (contained; does not crash the server).
    Failed(String),
}

impl fmt::Display for GenerationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("detached chunk generator is unavailable"),
            Self::InvalidPos => f.write_str("chunk or column position is out of bounds"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for GenerationError {}

/// Sampling fidelity for [`DetachedChunkGenerator::sample_column_grid`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColumnGridQuality {
    /// Exact vanilla vertical density lattice (8-block Y step, 8-block surface-rule depth).
    /// Matches undecorated [`GenerationStage::Surface`] columns without cave carving.
    Exact,
    /// Coarse-band accelerated sampling using a 64-block vertical band pass, shared 2D density
    /// planes, a coarser vertical lattice at wide `step`, and 2-block surface-rule depth at
    /// `step >= 16`.
    ///
    /// **What it drops:** thin overhangs and floating islands that fall between coarse vertical
    /// lattice samples or outside the detected surface band.
    Approximate,
}

/// One vertical run `[y0, y1)` (half-open, exclusive upper bound) of a single block state in a
/// sampled column.
///
/// Air runs are omitted: gaps between spans and heights above the highest span are air.
// no wire: returned only by the in-process `DetachedChunkGenerator::sample_column_grid`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnSpan {
    /// Lowest block Y in this run (inclusive).
    pub y0: i32,
    /// One above the highest block Y in this run (exclusive, `y0 < y1`).
    pub y1: i32,
    /// Index into [`ColumnGrid::blocks`].
    pub block: u32,
}

/// Palette-indexed grid of `side * side` vertical terrain columns at
/// `(origin[0] + dx * step, origin[1] + dz * step)` in row-major (`dz * side + dx`) order,
/// anchored on vanilla's `ChunkGenerator.getBaseColumn` and `getBaseHeight`.
///
/// All vertical spans live in one flat slice indexed per column (zero per-column heap
/// allocations), and block states and biomes are deduplicated into per-grid palettes.
/// Air runs are omitted from [`Self::column_spans`]; spans within each column are ordered
/// bottom-to-top (`y0 < y1`, non-overlapping).
// no wire: returned only by the in-process `DetachedChunkGenerator::sample_column_grid`.
// exhaustive: opaque grid value with private storage; constructed only by the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnGrid {
    origin: [i32; 2],
    step: i32,
    side: usize,
    blocks: Vec<BlockState>,
    biomes: Vec<BiomeKey>,
    column_biomes: Vec<Option<u32>>,
    column_surface_y: Vec<Option<i32>>,
    column_water_y: Vec<Option<i32>>,
    span_offsets: Vec<u32>,
    spans: Vec<ColumnSpan>,
}

impl ColumnGrid {
    /// Engine-only constructor from pre-validated flat arrays.
    // hidden: engine-only constructor; mods obtain grids from `DetachedChunkGenerator::sample_column_grid`.
    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        origin: [i32; 2],
        step: i32,
        side: usize,
        blocks: Vec<BlockState>,
        biomes: Vec<BiomeKey>,
        column_biomes: Vec<Option<u32>>,
        column_surface_y: Vec<Option<i32>>,
        column_water_y: Vec<Option<i32>>,
        span_offsets: Vec<u32>,
        spans: Vec<ColumnSpan>,
    ) -> Self {
        Self {
            origin,
            step,
            side,
            blocks,
            biomes,
            column_biomes,
            column_surface_y,
            column_water_y,
            span_offsets,
            spans,
        }
    }

    /// World block `[x, z]` of column `(0, 0)`.
    pub fn origin(&self) -> [i32; 2] {
        self.origin
    }

    /// Block spacing between adjacent columns along X and Z.
    pub fn step(&self) -> i32 {
        self.step
    }

    /// Number of columns along each horizontal axis (`side * side` total).
    pub fn side(&self) -> usize {
        self.side
    }

    /// Deduplicated block-state palette referenced by [`ColumnSpan::block`].
    pub fn blocks(&self) -> &[BlockState] {
        &self.blocks
    }

    /// Deduplicated biome-key palette referenced by [`Self::column_biome_index`].
    pub fn biomes(&self) -> &[BiomeKey] {
        &self.biomes
    }

    fn index(&self, dx: usize, dz: usize) -> Option<usize> {
        (dx < self.side && dz < self.side).then(|| dz * self.side + dx)
    }

    /// Non-air vertical block spans at column `(dx, dz)`, ordered bottom-to-top.
    /// Returns an empty slice for void columns or out-of-range indices.
    pub fn column_spans(&self, dx: usize, dz: usize) -> &[ColumnSpan] {
        let Some(idx) = self.index(dx, dz) else {
            return &[];
        };
        let start = self.span_offsets[idx] as usize;
        let end = self.span_offsets[idx + 1] as usize;
        &self.spans[start..end]
    }

    /// Biome at column `(dx, dz)`, or `None` for void columns or out-of-range indices.
    pub fn column_biome(&self, dx: usize, dz: usize) -> Option<&BiomeKey> {
        let idx = self.column_biome_index(dx, dz)? as usize;
        self.biomes.get(idx)
    }

    /// Index into [`Self::biomes`] for column `(dx, dz)`, or `None` for void / out-of-range.
    pub fn column_biome_index(&self, dx: usize, dz: usize) -> Option<u32> {
        let idx = self.index(dx, dz)?;
        self.column_biomes[idx]
    }

    /// Vanilla `OCEAN_FLOOR` height (one above the highest solid non-fluid block) at `(dx, dz)`,
    /// matching `ChunkGenerator.getBaseHeight(..., Heightmap.Types.OCEAN_FLOOR_WG)`.
    pub fn column_surface_y(&self, dx: usize, dz: usize) -> Option<i32> {
        let idx = self.index(dx, dz)?;
        self.column_surface_y[idx]
    }

    /// One above the highest fluid block sitting above the solid surface at `(dx, dz)`, or `None`
    /// on dry land or void columns.
    pub fn column_water_y(&self, dx: usize, dz: usize) -> Option<i32> {
        let idx = self.index(dx, dz)?;
        self.column_water_y[idx]
    }
}

// hidden: engine-only backend trait; mods interact with `DetachedChunkGenerator`.
#[doc(hidden)]
pub trait DetachedGeneratorBackend: Send + Sync + 'static {
    fn generate_chunk(
        &self,
        pos: [i32; 2],
        stage: GenerationStage,
    ) -> Result<ChunkSnapshot, GenerationError>;

    fn sample_column_grid(
        &self,
        origin: [i32; 2],
        step: i32,
        side: usize,
        quality: ColumnGridQuality,
    ) -> Result<ColumnGrid, GenerationError>;
}

/// Thread-safe, read-only handle to a server level's world generator.
///
/// Obtained from [`crate::LevelRef::detached_generator`]. Safe to clone and invoke on background
/// worker threads (`Send + Sync + 'static`). Executes purely in memory without mutating the live
/// world, streaming tickets, or save directory. Once the level closes, every call returns
/// `Err(GenerationError::Unavailable)` and idle worker state is released immediately.
// no wire: in-process thread-safe handle to the level's world generator for worker threads.
// exhaustive: opaque handle with private backend field; constructed only by the engine.
#[derive(Clone)]
pub struct DetachedChunkGenerator {
    backend: Arc<dyn DetachedGeneratorBackend>,
}

impl DetachedChunkGenerator {
    // hidden: engine-only constructor; mods obtain generators from `LevelRef::detached_generator`.
    #[doc(hidden)]
    pub fn from_backend(backend: Arc<dyn DetachedGeneratorBackend>) -> Self {
        Self { backend }
    }

    /// Generates one chunk up to `stage` purely in memory on the caller's thread and returns it
    /// as an immutable [`ChunkSnapshot`].
    ///
    /// - Never adds the chunk to the live world or save directory.
    /// - Never fires chunk-load or chunk-save hooks.
    /// - Bit-exact with live worldgen for [`GenerationStage::Biomes`], [`GenerationStage::Noise`],
    ///   [`GenerationStage::Surface`], and [`GenerationStage::Carvers`].
    /// - [`GenerationStage::Features`] and [`GenerationStage::Light`] run decoration over a 3x3
    ///   detached scratch neighbourhood and are not guaranteed identical to the saved world.
    /// - Only [`GenerationStage::Light`] computes light (`has_light() == true`); earlier stages
    ///   never fabricate light (`has_light() == false`).
    /// - Returns `Err(GenerationError::Unavailable)` once the level closes.
    pub fn generate_chunk(
        &self,
        pos: [i32; 2],
        stage: GenerationStage,
    ) -> Result<ChunkSnapshot, GenerationError> {
        self.backend.generate_chunk(pos, stage)
    }

    /// Samples an aligned `side * side` grid of vertical terrain columns at
    /// `(origin[0] + dx * step, origin[1] + dz * step)` purely in memory on the caller's thread,
    /// without creating, holding, or loading chunks.
    ///
    /// Anchored on vanilla's `ChunkGenerator.getBaseColumn` and `getBaseHeight`. A single column
    /// query is `side = 1`.
    ///
    /// - Rejects `step <= 0`, `side == 0`, coordinate overflow, or out-of-bounds corners
    ///   (`!ChunkPos.isValid`) with `Err(GenerationError::InvalidPos)`.
    /// - Returns `Err(GenerationError::Unavailable)` once the level closes or for custom
    ///   generators without a noise column pipeline.
    pub fn sample_column_grid(
        &self,
        origin: [i32; 2],
        step: i32,
        side: usize,
        quality: ColumnGridQuality,
    ) -> Result<ColumnGrid, GenerationError> {
        self.backend.sample_column_grid(origin, step, side, quality)
    }
}

impl fmt::Debug for DetachedChunkGenerator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DetachedChunkGenerator")
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync + 'static>() {}

    #[test]
    fn detached_chunk_generator_is_send_sync() {
        assert_send_sync::<DetachedChunkGenerator>();
        assert_send_sync::<ColumnGrid>();
        assert_send_sync::<ColumnGridQuality>();
        assert_send_sync::<ColumnSpan>();
        assert_send_sync::<GenerationStage>();
        assert_send_sync::<GenerationError>();
    }
}
