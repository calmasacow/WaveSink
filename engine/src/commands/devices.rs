use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crate::audio::identity::{self, Identity};
use crate::audio::types::AppStream;
use crate::audio::{icons, steam};
use crate::mixer::state::MixerState;
use crate::persistence::assignments::identity_key;
use crate::state::{lock, AppState};

/// How often the poll force-saves app history to refresh `last_seen` on disk.
const SEEN_FLUSH_SECS: u64 = 15 * 60;

/// List live streams, record history, and enforce saved assignments - each
/// stream once, on first sight. Idempotent; the ticker and the UI both call it.
pub fn refresh_streams(state: &AppState) -> Result<Vec<AppStream>, String> {
    let _gate = state
        .refresh_gate
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let generation = lock(&state.inventory).generation;
    let mut streams = live_streams(state).inspect_err(|_| state.invalidate_streams())?;
    // A stream whose client facts are arriving may yet resolve to a different
    // identity, so recording/adopting/auto-routing it would stick.
    streams.retain(|s| s.settled);

    let now = crate::persistence::unix_now();

    // Plan auto-routing under the lock but do no blocking work - holding the
    // mutex across a disk save or backend call would stall other commands.
    let (seen_to_save, planned, rules_to_save) = {
        let mut mixer = state.lock_mixer()?;
        let mut structural_change = false;
        for stream in &streams {
            structural_change |= mixer.seen.upsert(
                &stream.match_prop,
                &stream.match_value,
                &stream.app_name,
                stream.icon_name.as_deref(),
                stream.icon_path.as_deref(),
                now,
            );
        }

        let (rules_changed, merged) = adopt_legacy(&mut mixer, &streams);
        structural_change |= merged;
        // A pure last_seen bump isn't structural, so without this flush an
        // unclean exit could make a daily-used app look stale enough to prune.
        if now.saturating_sub(mixer.seen_saved_at) >= SEEN_FLUSH_SECS {
            mixer.prune_stale_apps(now);
            mixer.seen_saved_at = now;
            structural_change = true;
        }

        // Hide ignored identities (also exempts them from auto-routing).
        streams.retain(|s| !mixer.seen.is_ignored(&s.match_prop, &s.match_value));

        let planned = mixer.plan_auto_routes(&streams);

        // User-chosen display names (in-memory read, cheap enough to keep
        // here).
        for stream in &mut streams {
            stream.alias = mixer
                .aliases
                .get(&stream.match_prop, &stream.match_value)
                .map(str::to_string);
        }

        // Snapshot for out-of-lock saves, only when something changed.
        (
            structural_change.then(|| mixer.seen.clone()),
            planned,
            rules_changed.then(|| (mixer.assignments.clone(), mixer.aliases.clone())),
        )
    };

    // The blocking work, with the lock released.
    if let Some(seen) = seen_to_save {
        if let Err(e) = seen.save() {
            eprintln!("wavesink: saving app history failed: {e}");
        }
    }
    if let Some((assignments, aliases)) = rules_to_save {
        if let Err(e) = assignments.save() {
            eprintln!("wavesink: saving migrated assignments failed: {e}");
        }
        if let Err(e) = aliases.save() {
            eprintln!("wavesink: saving migrated aliases failed: {e}");
        }
    }
    for (index, target, app_name) in planned {
        let Some(stream) = streams.iter_mut().find(|s| s.index == index) else {
            continue;
        };
        let result = state
            .backend
            .move_stream_to_sink(index, &target)
            .map_err(|e| e.to_string());
        if let Err(e) = &result {
            eprintln!("wavesink: auto-route of {app_name} (#{index}) failed: {e}");
        }
        state
            .lock_mixer()?
            .note_route(stream, &target, result.clone());
        // Reflect a successful move in the snapshot returned to the UI.
        if result.is_ok() {
            stream.assigned_sink = Some(target);
        }
    }

    let mut inventory = lock(&state.inventory);
    if inventory.generation == generation {
        inventory.streams = Some((Instant::now(), streams.clone()));
    }
    drop(inventory);
    Ok(streams)
}

/// How long the enforcer's last scan stands in for a new one.
const INVENTORY_MAX_AGE: Duration = Duration::from_secs(1);

/// The streams to show: the enforcer's latest scan, or a new one when that is
/// missing, old, or from before an edit.
pub fn shown_streams(state: &AppState) -> Result<Vec<AppStream>, String> {
    let recent = lock(&state.inventory)
        .streams
        .as_ref()
        .filter(|(at, _)| at.elapsed() < INVENTORY_MAX_AGE)
        .map(|(_, streams)| streams.clone());
    match recent {
        Some(streams) => Ok(streams),
        None => refresh_streams(state),
    }
}

/// The live streams as the UI sees them: identities resolved, icons found.
pub fn live_streams(state: &AppState) -> Result<Vec<AppStream>, String> {
    let mut streams = state
        .backend
        .list_app_streams()
        .map_err(|e| e.to_string())?;
    resolve_identities(state, &mut streams);
    Ok(streams)
}

/// Ask the process before the stream (see `audio::identity`); cached per
/// serial so `/proc` is read once per stream, not per tick.
fn resolve_identities(state: &AppState, streams: &mut [AppStream]) {
    let live: HashSet<u64> = streams.iter().map(|s| s.serial).collect();
    // The cache lock is not held over the `/proc` and Steam-library walk, or a
    // user command resolving a single stream would queue behind the whole tick.
    let known: Vec<Option<Identity>> = {
        let mut cache = state
            .identity_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cache.retain(|serial, _| live.contains(serial));
        streams
            .iter()
            .map(|s| cache.get(&s.serial).cloned())
            .collect()
    };
    let mut ids: Vec<Identity> = streams
        .iter()
        .zip(known)
        .map(|(s, known)| {
            known.unwrap_or_else(|| {
                identity::resolve(
                    &s.props,
                    &identity::Proc,
                    &icons::Desktops,
                    &steam::SteamLibrary,
                )
            })
        })
        .collect();
    let props: Vec<&HashMap<String, String>> = streams.iter().map(|s| &s.props).collect();
    identity::adopt_from_siblings(&mut ids, &props);
    {
        let mut cache = state
            .identity_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (stream, id) in streams.iter().zip(&ids) {
            // Unsettled facts may still change; don't cache them.
            if stream.settled {
                cache.insert(stream.serial, id.clone());
            }
        }
    }
    for (stream, id) in streams.iter_mut().zip(ids) {
        stream.match_prop = id.prop;
        stream.match_value = id.value;
        stream.app_name = id.display;
        stream.pid = id.pid;
    }

    let mut icons_by_identity = state
        .icon_cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let live: HashSet<String> = streams
        .iter()
        .map(|s| identity_key(&s.match_prop, &s.match_value))
        .collect();
    icons_by_identity.retain(|key, _| live.contains(key));
    for stream in streams.iter_mut() {
        let key = identity_key(&stream.match_prop, &stream.match_value);
        // An unsettled stream's facts may still change; look them up but
        // don't keep them.
        let facts = match icons_by_identity.get(&key) {
            Some(facts) => facts.clone(),
            None if stream.settled => icons_by_identity
                .entry(key)
                .or_insert_with(|| icon_facts(stream))
                .clone(),
            None => icon_facts(stream),
        };
        stream.icon_path = facts.icon_path;
        if let Some(name) = facts.display_name {
            stream.app_name = name;
        }
    }
}

/// Icon and name for a freshly identified stream: the desktop entry's name
/// beats a bare exe or stream name, never a process identity's own.
fn icon_facts(stream: &AppStream) -> icons::IconFacts {
    let binary =
        (stream.match_prop == "application.process.binary").then_some(stream.match_value.as_str());
    let resolved = icons::resolve(
        &stream.app_name,
        binary,
        stream.icon_name.as_deref(),
        stream.pid,
    );
    let renames =
        !identity::is_process_prop(&stream.match_prop) || stream.match_prop == identity::PROP_EXE;
    icons::IconFacts {
        icon_path: icons::identity_icon(
            &stream.match_prop,
            &stream.match_value,
            resolved.icon_path,
        ),
        display_name: resolved.display_name.filter(|_| renames),
    }
}

/// Carry legacy stream-keyed rules, aliases and ignores over to the process
/// identity; the legacy rule stays, a generic one may route another game.
fn adopt_legacy(mixer: &mut MixerState, streams: &[AppStream]) -> (bool, bool) {
    let (mut rules, mut history) = (false, false);
    for stream in streams {
        if !identity::is_process_prop(&stream.match_prop) {
            continue;
        }
        let (prop, value) = (&stream.match_prop, &stream.match_value);
        let matchers = identity::legacy_matchers(&stream.props);
        if mixer
            .assignments
            .adopt_all(&matchers, prop, value)
            .is_some()
        {
            rules = true;
        }
        for (lprop, lvalue) in matchers {
            // The legacy alias stays: another app may share the stream name,
            // and an older version still reads it.
            if mixer.aliases.get(prop, value).is_none() {
                if let Some(alias) = mixer.aliases.get(&lprop, &lvalue).map(str::to_string) {
                    mixer.aliases.set(prop, value, &alias);
                    rules = true;
                }
            }
            if let Some(legacy) = mixer.seen.get(&lprop, &lvalue).cloned() {
                if legacy.ignored {
                    mixer.seen.set_ignored(prop, value, true);
                }
                mixer.seen.forget(&lprop, &lvalue);
                history = true;
            }
        }
    }
    (rules, history)
}

pub(crate) fn initialize_graph(state: &AppState) -> Result<(), String> {
    let _startup = state
        .profile_switch
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.lock_mixer()?.initialized {
        return Ok(());
    }
    let (model, eq, prefs) = {
        let mut mixer = state.lock_mixer()?;
        // Channels reach speakers only through mixes; make sure one plays.
        let moved = crate::audio::hdmi::repin(&mut mixer.routing);
        if mixer.routing.ensure_an_output() || moved {
            let _ = mixer.routing.save();
        }
        (mixer.routing.clone(), mixer.eq.clone(), mixer.prefs.clone())
    };
    crate::commands::graph::bring_up(state, &model, &eq, &prefs)?;
    state.lock_mixer()?.initialized = true;

    // First run: capture the current layout as the "Default" profile, a
    // known-good state to come back to, and make it the active profile.
    if matches!(crate::persistence::profiles::list(), Ok(list) if list.is_empty()) {
        let mut mixer = state.lock_mixer()?;
        let default = crate::persistence::profiles::Profile::snapshot("Default", &mixer, None);
        match crate::persistence::profiles::save(&default) {
            Ok(()) => {
                mixer.active_profile = Some(default.name.clone());
                mixer.active_trigger = None; // the Default profile has no trigger
                let _ = crate::persistence::active::save(Some(&default.name));
            }
            Err(e) => eprintln!("wavesink: creating Default profile failed: {e}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::mock::{stream, MockBackend};
    use crate::persistence::testing::TempConfig;
    use std::sync::Arc;

    #[test]
    fn refresh_enforces_an_assignment_once() {
        let _cfg = TempConfig::new("refresh-once");
        let backend = Arc::new(MockBackend::with_streams(vec![stream(
            7, 100, "Firefox", None,
        )]));
        let state = AppState::new(backend.clone());
        {
            let mut mixer = state.lock_mixer().expect("mixer");
            mixer.init_test_defaults();
            mixer
                .assignments
                .set("application.name", "Firefox", "sink_game");
        }

        refresh_streams(&state).expect("first pass");
        assert_eq!(backend.moves(), vec![(7, "sink_game".to_string())]);

        // The user drags it elsewhere in pavucontrol; the ticker must leave
        // that alone rather than dragging the stream back on the next pass.
        backend.set_assigned(7, Some("sink_chat"));
        refresh_streams(&state).expect("second pass");
        assert_eq!(
            backend.moves().len(),
            1,
            "a manual re-route must not be fought"
        );
    }

    fn firefox_state(backend: &Arc<MockBackend>) -> AppState {
        let state = AppState::new(backend.clone());
        let mut mixer = state.lock_mixer().expect("mixer");
        mixer.init_test_defaults();
        mixer
            .assignments
            .set("application.name", "Firefox", "sink_game");
        drop(mixer);
        state
    }

    fn skip_wait(state: &AppState) {
        for failed in state
            .lock_mixer()
            .expect("mixer")
            .failed_routes
            .values_mut()
        {
            failed.retry_at = Instant::now();
        }
    }

    #[test]
    fn a_failed_auto_route_is_retried_until_it_lands_or_gives_up() {
        use crate::mixer::state::MAX_ROUTE_ATTEMPTS;
        use std::sync::atomic::Ordering;
        let _cfg = TempConfig::new("refresh-retry");
        let firefox = || vec![stream(7, 100, "Firefox", None)];

        let backend = Arc::new(MockBackend::with_streams(firefox()));
        backend.failing_moves.store(1, Ordering::Relaxed);
        let state = firefox_state(&backend);
        refresh_streams(&state).expect("fails");
        refresh_streams(&state).expect("waits");
        assert_eq!(backend.moves().len(), 1, "no retry before its time");
        skip_wait(&state);
        refresh_streams(&state).expect("retries");
        assert_eq!(backend.moves().len(), 2);
        assert!(state.lock_mixer().unwrap().failed_routes.is_empty());

        let backend = Arc::new(MockBackend::with_streams(firefox()));
        backend.failing_moves.store(u32::MAX, Ordering::Relaxed);
        let state = firefox_state(&backend);
        for _ in 0..MAX_ROUTE_ATTEMPTS + 3 {
            refresh_streams(&state).expect("pass");
            skip_wait(&state);
        }
        assert_eq!(backend.moves().len(), MAX_ROUTE_ATTEMPTS as usize);
        assert_eq!(state.lock_mixer().unwrap().failed_routes.len(), 1);
        // A manual retry that works clears the failure.
        backend.failing_moves.store(0, Ordering::Relaxed);
        crate::commands::routing::route_app(&state, 7, "sink_game").expect("manual");
        assert!(state.lock_mixer().unwrap().failed_routes.is_empty());
    }

    #[test]
    fn a_failed_auto_route_is_dropped_when_the_stream_or_rule_moves_on() {
        use std::sync::atomic::Ordering;
        let _cfg = TempConfig::new("refresh-retry-stop");
        for case in ["moved", "rule", "gone"] {
            let backend = Arc::new(MockBackend::with_streams(vec![stream(
                7, 100, "Firefox", None,
            )]));
            backend.failing_moves.store(1, Ordering::Relaxed);
            let state = firefox_state(&backend);
            refresh_streams(&state).expect("fails");
            skip_wait(&state);
            match case {
                "moved" => backend.set_assigned(7, Some("sink_chat")),
                "rule" => state.lock_mixer().unwrap().assignments.set(
                    "application.name",
                    "Firefox",
                    "sink_chat",
                ),
                // Its node id now belongs to another app.
                _ => backend.replace_streams(vec![stream(7, 200, "Zoom", None)]),
            }
            refresh_streams(&state).expect("pass");
            assert_eq!(backend.moves().len(), 1, "{case}");
            assert!(
                state.lock_mixer().unwrap().failed_routes.is_empty(),
                "{case}"
            );
        }
    }

    #[test]
    fn a_shown_inventory_reuses_the_last_scan_until_an_edit() {
        let _cfg = TempConfig::new("inventory");
        let backend = Arc::new(MockBackend::with_streams(vec![stream(
            7, 100, "Firefox", None,
        )]));
        let state = firefox_state(&backend);
        let scans = || {
            let calls = backend.calls();
            calls
                .iter()
                .filter(|c| **c == crate::audio::mock::Call::ListStreams)
                .count()
        };
        refresh_streams(&state).expect("enforcer");
        let shown = shown_streams(&state).expect("shown");
        assert_eq!(shown[0].assigned_sink.as_deref(), Some("sink_game"));
        assert_eq!(scans(), 1);
        crate::commands::apps::set_app_ignored_on(
            &state,
            "application.name".into(),
            "Firefox".into(),
            true,
        )
        .expect("ignore");
        assert!(shown_streams(&state).expect("fresh").is_empty());
        assert_eq!(scans(), 2);
    }

    #[test]
    fn refresh_adopts_a_legacy_rule_into_the_process_identity() {
        let _cfg = TempConfig::new("refresh-migrate");
        // A sandboxed Spotify: identity comes from the portal app id (no
        // /proc involved), while the rule on disk is keyed the old way.
        let mut spotify = stream(7, 100, "Spotify", None);
        spotify.props.insert(
            "pipewire.access.portal.app_id".into(),
            "com.spotify.Client".into(),
        );
        spotify
            .props
            .insert("pipewire.access".into(), "flatpak".into());
        spotify
            .props
            .insert("application.process.id".into(), "2".into());
        let backend = Arc::new(MockBackend::with_streams(vec![spotify]));
        let state = AppState::new(backend.clone());
        {
            let mut mixer = state.lock_mixer().expect("mixer");
            mixer.init_test_defaults();
            mixer
                .assignments
                .set("application.name", "Spotify", "sink_music");
            mixer.aliases.set("application.name", "Spotify", "Tunes");
            mixer
                .seen
                .upsert("application.name", "Spotify", "Spotify", None, None, 1);
        }

        let streams = refresh_streams(&state).expect("pass");

        assert_eq!(streams[0].match_prop, identity::PROP_FLATPAK);
        assert_eq!(streams[0].match_value, "com.spotify.Client");
        assert_eq!(streams[0].pid, None, "a sandbox pid is never trusted");
        assert_eq!(
            backend.moves(),
            vec![(7, "sink_music".to_string())],
            "the legacy rule routes the new identity"
        );
        let mixer = state.lock_mixer().expect("mixer");
        assert_eq!(
            mixer
                .assignments
                .sink_for(identity::PROP_FLATPAK, "com.spotify.Client"),
            Some("sink_music")
        );
        assert_eq!(
            mixer.assignments.sink_for("application.name", "Spotify"),
            Some("sink_music"),
            "the legacy rule is kept, never deleted"
        );
        assert_eq!(
            mixer
                .aliases
                .get(identity::PROP_FLATPAK, "com.spotify.Client"),
            Some("Tunes")
        );
        assert_eq!(
            mixer.aliases.get("application.name", "Spotify"),
            Some("Tunes"),
            "the legacy alias is kept for older versions and shared names"
        );
        assert!(
            mixer.seen.get("application.name", "Spotify").is_none(),
            "history merged"
        );
        assert!(mixer
            .seen
            .get(identity::PROP_FLATPAK, "com.spotify.Client")
            .is_some());
        drop(mixer);

        // The user unassigns the app. The legacy rule is still on disk and
        // the app is still playing: the next refresh must not bring it back.
        state
            .lock_mixer()
            .expect("mixer")
            .assignments
            .remove(identity::PROP_FLATPAK, "com.spotify.Client");
        refresh_streams(&state).expect("second pass");
        let mixer = state.lock_mixer().expect("mixer");
        assert!(
            mixer
                .assignments
                .sink_for(identity::PROP_FLATPAK, "com.spotify.Client")
                .is_none(),
            "an unassigned app must stay unassigned"
        );
        assert_eq!(backend.moves().len(), 1, "no second move");
    }

    #[test]
    fn refresh_leaves_unassigned_apps_alone() {
        let _cfg = TempConfig::new("refresh-unassigned");
        let backend = Arc::new(MockBackend::with_streams(vec![stream(
            9, 300, "Spotify", None,
        )]));
        let state = AppState::new(backend.clone());
        state.lock_mixer().expect("mixer").init_test_defaults();

        let streams = refresh_streams(&state).expect("pass");
        assert!(backend.moves().is_empty());
        assert_eq!(streams.len(), 1);
    }
}
