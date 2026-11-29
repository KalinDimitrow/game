# Asset loading — deferred ideas

Ideas for `src/systems/asset_loading/mod.rs`, left for later. Nothing here is
implemented.

## Current shape

- `LoadingPhase` trait: `next()` + `initiate()`; `initiate()` maps each phase to
  its own system with an exhaustive `match`.
- `add_loading_phases::<P>()` registers, per phase: start log + `initiate()` on
  `OnEnter`, `poll_phase` on `Update`, `clean_phase` on `OnExit`.
- `AssetTracker`: `handles[..pending]` are unconfirmed; `ready()` swaps loaded
  handles out of that range, errors on the first failure.
- Phase 1 loads `phase2.ron` (`RonLoader<Phase2Assets>`); phase 2 reads it and
  loads the listed glTFs.

## Boilerplate reduction

What repeats today for every RON-driven phase:

1. a struct for the file + `init_asset` + `register_asset_loader(RonLoader)`
2. a resource holding just its handle (`Phase2AssetsHandle`)
3. in the previous phase: load, track, insert the handle resource
4. in the phase itself: look the file up, error if missing, then `load` + `track`
   + collect for every path

And every phase enum copies `fn next()`.

### 1. Default `next()` (no macro) — do first

```rust
pub trait LoadingPhase: SubStates + Copy + IntoEnumIterator {
    fn next(self) -> Option<Self> {
        Self::iter().skip_while(|p| *p != self).nth(1)
    }
    fn initiate(self) -> ScheduleConfigs<ScheduleSystem>;
}
```

Removes the copies and the need for `FromRepr` / `#[repr(usize)]`.

### 2. Generic helpers for "phase N loads a RON file, phase N+1 reads it" (no macro) — do first

```rust
#[derive(Resource)]
pub struct PhaseFile<T: Asset>(Handle<T>);

#[derive(SystemParam)]
pub struct PhaseLoader<'w> {
    server: Res<'w, AssetServer>,
    tracker: ResMut<'w, AssetTracker>,
}
impl PhaseLoader<'_> {
    pub fn load<A: Asset>(&mut self, path: impl Into<AssetPath<'static>>) -> Handle<A>; // load + track
    pub fn load_file<T: Asset>(&mut self, path: &'static str, commands: &mut Commands); // + insert PhaseFile<T>
    pub fn load_all<L: Loadable>(&mut self, raw: &L::Raw) -> L;
}

#[derive(SystemParam)]
pub struct ReadFile<'w, T: Asset> { /* Res<PhaseFile<T>> + Res<Assets<T>> */ }
impl<T: Asset> ReadFile<'_, T> {
    pub fn get(&self) -> Result<&T, BevyError>; // error names the file
}
```

`Loadable` is a small trait implemented for `Handle<A>` (raw = `String`), `Vec<_>`,
`HashMap<K, _>` and `Option<_>`: it maps the path-string form from the file to
the same shape with handles. Loading still happens in our phase system and is
tracked by our tracker — Bevy does not resolve anything implicitly.

Phases would look like:

```rust
fn initiate_phase1(mut loader: PhaseLoader, mut commands: Commands) {
    loader.load::<ButtonConfig>(BUTTON_CONFIG_ASSET_PATH);
    loader.load_file::<Phase2Assets>(PHASE2_ASSETS_PATH, &mut commands);
}

fn initiate_phase2(mut loader: PhaseLoader, file: ReadFile<Phase2Assets>, mut commands: Commands) -> Result<(), BevyError> {
    let animations = loader.load_all(&file.get()?.character_animations);
    commands.insert_resource(CharacterGltfHandles { animations });
    Ok(())
}
```

`PhaseFile<T>` replaces every `PhaseNAssetsHandle`; `PhaseLoader` makes it
impossible to load without tracking.

### 3. `#[derive(Loadable)]` — once a RON file has several path fields

Removes the remaining repetition: one `load_all` per field and keeping a
"strings" struct and a "handles" struct in sync.

```rust
#[derive(Loadable)]
pub struct CharacterAssets {
    pub animations: HashMap<CharacterAnimationState, Handle<Gltf>>,
    pub model: Handle<Gltf>,
    pub move_speed: f32,
}
```

Generates `CharacterAssetsFile` (deserializable, strings in place of handles) and
`impl Loadable for CharacterAssets`, so
`loader.load_all::<CharacterAssets>(file.get()?)` yields a ready resource and
resources like `CharacterGltfHandles` become unnecessary. Plain fields pass
through unchanged; nested structs work if they derive `Loadable` too.

Cost: a separate `game_macros` proc-macro crate (Cargo workspace).

### 4. Macro for the phase enum — not recommended

A `macro_rules!` generating the enum and `initiate()` from
`Phase1 => initiate_phase1, …`. After (1) the remaining `match` is a few lines;
the macro would mostly hide the enum.

## Other deferred items

- **Error handling**: a failed load currently stops the game via Bevy's default
  error handler. Later: a proper error state/screen.
- **Progress / loading screen**: `AssetTracker` already has `handles` and
  `pending`; expose a `(done, total)` per phase.
- **Hot reload**: phase systems run once on `OnEnter`. Reacting to
  `AssetEvent::Modified` of the RON files would re-run the relevant step.
- **Format of the phase RON files**: current `phase2.ron` is a prototype
  (`character_animations: { State: "path" }`); location and shape to be decided.
- **World loading system**: the world is spawned on `OnEnter(Playing)`, after
  the loading phases, but its assets (`test_world.scn.ron`, `character.glb`,
  `ground_tile.glb`) are not loaded in advance — the character mesh appears
  once `character.glb` finishes loading. A dedicated world system (rules,
  characters, spawning from a world description) should load them beforehand.
- **Character animation setup polls**: `finish_character_initialization` checks
  every frame in `Playing` for a spawned scene without a graph. It should
  attach the graph at construction (`WorldInstanceReady` observer) instead.
  `GameState::Initialize` is unused.
- **Animation `.glb` files are not animation-only**: each contains the full
  mesh, skin and 4 textures (~62 MB each, ~250 MB for 3 clips). Fix in
  `tools/convert_fbx_to_glb.sh` (export animations only).
- **Leftovers in `asset_loading/mod.rs`**: unused `AppState`, unused imports,
  empty `configure_sets`, copied variant comments on `AssetLoadingStates`.
