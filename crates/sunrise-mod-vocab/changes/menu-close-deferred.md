# MenuRef::close deferred commit and unified menu_extra MAX_DATA

- `MenuRef::close` inside a client transaction now defers sending `ContainerClose`
  and tearing down the local container screen until the outermost client transaction
  commits; aborting the transaction or replacing the menu before commit drops the
  close. Returning `true` means accepted for commit (or closed immediately outside
  a transaction); returning `false` means refused (including send-credit backpressure
  while joined and not reconfiguring).
- `sunrise:menu_extra` now uses one extra-data budget (`1,048,547` bytes, vanilla's
  1 MiB clientbound custom payload limit minus the 29-byte rev-3 envelope) across all
  revisions for both `menu_extra_data` and `PlayerRef::open_mod_menu`.
