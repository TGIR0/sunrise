# `java_math::mth_sin` and `java_math::mth_cos` expose vanilla's `Mth` sine table

`mod_api::java_math` now exports `mth_sin` and `mth_cos`, the engine's `Mth.sin` and `Mth.cos`: a 65,536-entry float table indexed from a double angle in radians. They are additions; nothing to migrate. The built-in GeckoLib library uses `mth_cos` for Molang `math.cos` instead of a private copy of the table (#7173).
