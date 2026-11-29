
use std::collections::HashMap;
use std::marker::PhantomData;
use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext, RecursiveDependencyLoadState};
use bevy::ecs::schedule::ScheduleConfigs;
use bevy::ecs::system::ScheduleSystem;
use crate::prelude::*;
use bevy::prelude::*;
use bevy::tasks::futures_lite::StreamExt;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use strum::{EnumIter, IntoEnumIterator, FromRepr};

#[derive(States, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AppState {
    #[default]
    Boot,
    InGame,
}

#[derive(SubStates, Debug, Clone, Copy, PartialEq, Eq, Hash, Default, EnumIter, FromRepr)]
#[source(GameState = GameState::Loading)]
#[repr(usize)]
pub enum AssetLoadingStates {
    #[default]
    Phase1,       // Normal gameplay, no menus open
    Phase2,     // Game paused menu open
    Phase3,  // Inventory panel open
}

/// A sequence of loading steps run inside [`GameState::Loading`]. Each phase
/// starts with its own [`initiate`](Self::initiate) system on entering it and
/// ends once every handle it passed to [`AssetTracker::track`] is loaded; after
/// the last phase the game moves to [`GameState::Playing`].
pub trait LoadingPhase: SubStates + Copy + IntoEnumIterator {
    fn next(self) -> Option<Self>;

    fn initiate(self) -> ScheduleConfigs<ScheduleSystem>;
}

impl LoadingPhase for AssetLoadingStates {
    fn next(self) -> Option<Self> {
        Self::from_repr(self as usize + 1)
    }

    fn initiate(self) -> ScheduleConfigs<ScheduleSystem> {
        match self {
            Self::Phase1 => initiate_phase1.into_configs(),
            Self::Phase2 => initiate_phase2.into_configs(),
            Self::Phase3 => initiate_phase3.into_configs(),
        }
    }
}


#[derive(Resource, Default)]
pub struct AssetHolder {
    handles: Vec<UntypedHandle>,
}

impl AssetHolder {
    pub fn add(&mut self, handles: &mut Vec<UntypedHandle>) {
        self.handles.append(handles);
    }
}
#[derive(Resource, Default)]
pub struct AssetTracker {
    handles: Vec<UntypedHandle>,
    pending: usize,
}

impl AssetTracker {
    pub fn track(&mut self, handle: impl Into<UntypedHandle>) {
        self.handles.push(handle.into());
        let last = self.handles.len() - 1;
        self.handles.swap(self.pending, last);
        self.pending += 1;
    }

    /// `Ok(true)` once every handle of the phase and all of its dependencies are
    /// loaded; `Err` naming the handle on the first failure.
    pub fn ready(&mut self, asset_server: &AssetServer) -> Result<bool, BevyError> {
        let mut first: usize = 0;
        while first < self.pending {
            let handle = &self.handles[first];
            match asset_server.recursive_dependency_load_state(handle.id()) {
                RecursiveDependencyLoadState::Loaded => {
                    info!("loaded {}", Self::name(handle));
                    self.pending -= 1;
                    self.handles.swap(first, self.pending);
                }
                RecursiveDependencyLoadState::Failed(error) => {
                    return Err(format!("failed to load {}: {error}", Self::name(handle)).into());
                }
                RecursiveDependencyLoadState::NotLoaded | RecursiveDependencyLoadState::Loading => {
                    first += 1;
                }
            }
        }

        Ok(self.pending == 0)
    }

    fn name(handle: &UntypedHandle) -> String {
        handle
            .path()
            .map_or_else(|| format!("{:?}", handle.id()), ToString::to_string)
    }

    fn take_handles(&mut self) -> Vec<UntypedHandle> {
        self.pending = 0;
        std::mem::take(&mut self.handles)
    }
}

/// Loads a RON file into `T` as-is; any paths it contains stay plain strings
/// for the reading phase to load itself.
#[derive(TypePath)]
pub struct RonLoader<T>(PhantomData<fn() -> T>);

impl<T> Default for RonLoader<T> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<T: Asset + DeserializeOwned> AssetLoader for RonLoader<T> {
    type Asset = T;
    type Settings = ();
    type Error = BevyError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<T, BevyError> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(ron::de::from_bytes(&bytes)?)
    }

    fn extensions(&self) -> &[&str] {
        &["ron"]
    }
}

#[derive(Asset, TypePath, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Phase2Assets {
    pub character_animations: HashMap<CharacterAnimationState, String>,
}

#[derive(Resource)]
struct Phase2AssetsHandle(Handle<Phase2Assets>);

fn initiate_phase1(
    mut tracker: ResMut<AssetTracker>,
    asset_server: Res<AssetServer>,
    mut commands: Commands,
) {
    tracker.track(asset_server.load::<ButtonConfig>(BUTTON_CONFIG_ASSET_PATH));

    let phase2: Handle<Phase2Assets> = asset_server.load(PHASE2_ASSETS_PATH);
    tracker.track(phase2.clone());
    commands.insert_resource(Phase2AssetsHandle(phase2));
}

fn initiate_phase2(
    mut tracker: ResMut<AssetTracker>,
    asset_server: Res<AssetServer>,
    mut commands: Commands,
    phase2: Res<Phase2AssetsHandle>,
    phase2_assets: Res<Assets<Phase2Assets>>,
) -> Result<(), BevyError> {
    let list = phase2_assets
        .get(&phase2.0)
        .ok_or_else(|| format!("{PHASE2_ASSETS_PATH} is not loaded on entering Phase2"))?;

    let animations: HashMap<_, _> = list
        .character_animations
        .iter()
        .map(|(&state, path)| {
            let handle: Handle<Gltf> = asset_server.load(path.clone());
            tracker.track(handle.clone());
            (state, handle)
        })
        .collect();
    commands.insert_resource(CharacterGltfHandles { animations });
    Ok(())
}

fn initiate_phase3(
    mut commands: Commands,
    gltf_handles: Res<CharacterGltfHandles>,
    gltfs: Res<Assets<Gltf>>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
) -> Result<(), BevyError> {
    let mut graph = AnimationGraph::new();
    let root = graph.root;
    let mut nodes = HashMap::new();

    for (&state, handle) in &gltf_handles.animations {
        let gltf = gltfs.get(handle).ok_or_else(|| {
            format!("character glTF for {state:?} is not in `Assets<Gltf>` on entering Initialize")
        })?;

        // Each animation-only file has exactly one clip, named after its own
        // source file by the conversion script - take whichever one it is
        // rather than hardcoding an exact internal name.
        let clip = gltf
            .named_animations
            .values()
            .next()
            .ok_or_else(|| format!("character glTF for {state:?} has no animation clip"))?
            .clone();

        // Bevy matches a clip's curves to scene entities by bone name
        // (`AnimationTargetId`), not by which file the clip came from, so
        // clips from entirely separate glTF files all apply correctly to the
        // mesh's skeleton once `finish_character_initialization` attaches
        // this graph to its `AnimationPlayer`.
        nodes.insert(state, graph.add_clip(clip, 1.0, root));
    }

    let graph_handle = graphs.add(graph);
    commands.insert_resource(CharacterAnimations { nodes, graph_handle });
    Ok(())
}

pub struct AssetLoaderPlugin;

impl AssetLoaderPlugin {
    fn init_resources(&self, app: &mut App) {
        app.init_resource::<CharacterGltfHandles>()
            .init_asset::<Phase2Assets>()
            .register_asset_loader(RonLoader::<Phase2Assets>::default());
    }

    fn configure_sets(&self, app: &mut App) {}

    fn configure_scheduler(&self, app: &mut App) {
        add_loading_phases::<AssetLoadingStates>(app);
    }
}

pub fn add_loading_phases<P: LoadingPhase>(app: &mut App) {
    app.init_resource::<AssetTracker>()
        .init_resource::<AssetHolder>()
        .add_sub_state::<P>();
    for phase in P::iter() {
        app.add_systems(OnEnter(phase), (log_phase_started::<P>, phase.initiate()).chain());
        app.add_systems(Update, poll_phase::<P>.run_if(in_state(phase)));
        app.add_systems(OnExit(phase), clean_phase);
    }
}

fn log_phase_started<P: LoadingPhase>(phase: Res<State<P>>) {
    info!("{:?} started", phase.get());
}

pub fn poll_phase<P: LoadingPhase>(
    asset_server: Res<AssetServer>,
    mut tracker: ResMut<AssetTracker>,
    phase: Res<State<P>>,
    mut next_phase: ResMut<NextState<P>>,
    mut next_state: ResMut<NextState<GameState>>,
) -> Result<(), BevyError> {
    if tracker.ready(&asset_server)? {
        info!("{:?} finished", phase.get());
        if let Some(next) = phase.get().next() {
            next_phase.set(next);
        } else {
            next_state.set(GameState::Playing);
        }
    }

    Ok(())
}

pub fn clean_phase(
    mut asset_holder: ResMut<AssetHolder>,
    mut tracker: ResMut<AssetTracker>,
) -> Result<(), BevyError> {
    asset_holder.add(&mut tracker.take_handles());
    Ok(())
}

impl Plugin for AssetLoaderPlugin {
    fn build(&self, app: &mut App) {
        self.init_resources(app);
        self.configure_sets(app);
        self.configure_scheduler(app);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::{Duration, Instant};

    use bevy::asset::io::Reader;
    use bevy::asset::{AssetLoader, AssetPlugin, LoadContext};
    use bevy::state::app::StatesPlugin;

    use super::*;

    #[derive(Asset, TypePath)]
    struct Text;

    #[derive(Default, TypePath)]
    struct TextLoader;

    impl AssetLoader for TextLoader {
        type Asset = Text;
        type Settings = ();
        type Error = BevyError;

        async fn load(
            &self,
            reader: &mut dyn Reader,
            _: &(),
            _: &mut LoadContext<'_>,
        ) -> Result<Text, BevyError> {
            reader.read_to_end(&mut Vec::new()).await?;
            Ok(Text)
        }

        fn extensions(&self) -> &[&str] {
            &["txt"]
        }
    }

    #[derive(Resource, Default)]
    struct Events(Vec<String>);

    #[derive(Resource)]
    struct Loaded(Vec<Handle<Text>>);

    fn load(paths: &'static [&'static str]) -> impl Fn(ResMut<AssetTracker>, Res<AssetServer>, ResMut<Events>, Commands) {
        move |mut tracker, server, mut events, mut commands| {
            let handles: Vec<Handle<Text>> = paths.iter().map(|path| server.load(*path)).collect();
            for handle in &handles {
                tracker.track(handle.clone());
            }
            events.0.push(format!("started {paths:?}"));
            commands.insert_resource(Loaded(handles));
        }
    }

    fn check_previous_loaded(name: &'static str) -> impl Fn(Res<Loaded>, Res<Assets<Text>>, ResMut<Events>) {
        move |loaded, texts, mut events| {
            let all = loaded.0.iter().all(|handle| texts.contains(handle));
            events.0.push(format!("{name} sees previous loaded: {all}"));
        }
    }

    #[derive(SubStates, Debug, Clone, Copy, PartialEq, Eq, Hash, Default, EnumIter, FromRepr)]
    #[source(GameState = GameState::Loading)]
    #[repr(usize)]
    enum TestPhase {
        #[default]
        Assets,
        NoAssets,
        Last,
    }

    impl LoadingPhase for TestPhase {
        fn next(self) -> Option<Self> {
            Self::from_repr(self as usize + 1)
        }

        fn initiate(self) -> ScheduleConfigs<ScheduleSystem> {
            match self {
                Self::Assets => load(&["a.txt", "b.txt"]).into_configs(),
                Self::NoAssets => check_previous_loaded("NoAssets").into_configs(),
                Self::Last => (|mut events: ResMut<Events>| events.0.push("Last".into())).into_configs(),
            }
        }
    }

    #[derive(SubStates, Debug, Clone, Copy, PartialEq, Eq, Hash, Default, EnumIter, FromRepr)]
    #[source(GameState = GameState::Loading)]
    #[repr(usize)]
    enum MissingPhase {
        #[default]
        Only,
    }

    impl LoadingPhase for MissingPhase {
        fn next(self) -> Option<Self> {
            Self::from_repr(self as usize + 1)
        }

        fn initiate(self) -> ScheduleConfigs<ScheduleSystem> {
            load(&["a.txt", "missing.txt"]).into_configs()
        }
    }

    fn app<P: LoadingPhase>(name: &str) -> App {
        let mut app = app_without_phases(name);
        add_loading_phases::<P>(&mut app);
        app
    }

    fn app_without_phases(name: &str) -> App {
        let dir = std::env::temp_dir().join(format!("game_asset_loading_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["a.txt", "b.txt"] {
            std::fs::write(dir.join(file), file).unwrap();
        }

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin, asset_plugin(&dir)))
            .init_asset::<Text>()
            .init_asset_loader::<TextLoader>()
            .init_resource::<Events>()
            .init_state::<GameState>();
        app
    }

    fn asset_plugin(dir: &Path) -> AssetPlugin {
        AssetPlugin {
            file_path: dir.to_string_lossy().into_owned(),
            ..default()
        }
    }

    fn run_until_playing(app: &mut App) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while *app.world().resource::<State<GameState>>().get() != GameState::Playing {
            assert!(Instant::now() < deadline, "loading did not finish");
            app.update();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn phases_run_in_order_and_wait_for_their_assets() {
        let mut app = app::<TestPhase>("order");
        run_until_playing(&mut app);

        assert_eq!(
            app.world().resource::<Events>().0,
            [
                r#"started ["a.txt", "b.txt"]"#,
                "NoAssets sees previous loaded: true",
                "Last",
            ]
        );
        assert_eq!(app.world().resource::<AssetHolder>().handles.len(), 2);
    }

    #[test]
    fn shipped_phase2_assets_parse() {
        let contents = std::fs::read_to_string(Path::new(ASSET_ROOT_PATH).join(PHASE2_ASSETS_PATH)).unwrap();
        let list: Phase2Assets = ron::de::from_str(&contents).unwrap();
        assert!(!list.character_animations.is_empty());
    }

    #[test]
    #[should_panic(expected = "failed to load missing.txt")]
    fn missing_asset_stops_loading() {
        run_until_playing(&mut app::<MissingPhase>("missing"));
    }

    #[test]
    fn track_keeps_new_handles_pending_after_others_finished() {
        let mut app = app_without_phases("track");
        let server = app.world().resource::<AssetServer>().clone();
        let mut tracker = AssetTracker::default();
        tracker.track(server.load::<Text>("a.txt"));

        let deadline = Instant::now() + Duration::from_secs(10);
        while !tracker.ready(&server).unwrap() {
            assert!(Instant::now() < deadline, "a.txt did not load");
            app.update();
        }
        tracker.track(server.load::<Text>("b.txt"));

        assert_eq!(tracker.pending, 1);
        assert_eq!(tracker.handles[0].path().unwrap().to_string(), "b.txt");
    }
}
