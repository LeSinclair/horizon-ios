//! The home screen widget's data (`ios/Widget`): when the app goes to the background, the world
//! played last and the favourite servers (else the last one joined) go to `widget.json` in the
//! App Group folder, with the world's and servers' icons beside it. The widget pings the servers
//! itself; a tap opens `horizonmc://continue` or an invite link (`horizon_ios::invite_link`).
use super::Game;
use std::path::Path;

/// How many servers the widget lists at most (its large size).
const SERVERS: usize = 4;

impl Game<'_> {
    pub(super) fn write_widget_data(&self) {
        let Some(group) = horizon_ios::app_group_dir() else {
            return;
        };
        let Ok(game_dir) = std::env::current_dir() else {
            return;
        };
        let dir = Self::options_path()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| game_dir.clone());
        let last_server = horizon_client::ui_theme::preference(&dir, super::ios_input::LAST_SERVER)
            .filter(|s| !s.is_empty());
        if let Err(e) = write(&group, &game_dir, last_server.as_deref()) {
            log::warn!("widget data: {e}");
        }
    }
}

fn unix(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn write(group: &Path, game_dir: &Path, last_server: Option<&str>) -> std::io::Result<()> {
    let saves = game_dir.join("saves");
    let world = std::fs::read_dir(&saves).ok().and_then(|dir| {
        dir.flatten()
            .filter_map(|e| {
                let modified = e
                    .path()
                    .join("level.dat")
                    .metadata()
                    .ok()?
                    .modified()
                    .ok()?;
                Some((modified, e.path()))
            })
            .max()
    });
    let _ = std::fs::remove_file(group.join("world.png"));
    let world_json = match &world {
        Some((played, path)) => {
            if std::fs::copy(path.join("icon.png"), group.join("world.png")).is_err() {
                let _ = std::fs::remove_file(group.join("world.png"));
            }
            serde_json::json!({
                "name": path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                "played": unix(*played),
            })
        }
        None => serde_json::Value::Null,
    };
    let servers_dat = horizon_client::multiplayer::servers_file(&saves);
    let entries = horizon_protocol::servers::load(&servers_dat);
    let favourites = horizon_client::multiplayer::favourites(&servers_dat);
    let mut picked: Vec<(String, String, Option<String>)> = entries
        .iter()
        .filter(|e| favourites.contains(&e.ip))
        .map(|e| (e.name.clone(), e.ip.clone(), e.icon.clone()))
        .collect();
    if let Some(last) = last_server
        && !picked.iter().any(|(_, ip, _)| ip == last)
    {
        let known = entries.iter().find(|e| e.ip == last);
        picked.push((
            known.map_or_else(|| last.to_owned(), |e| e.name.clone()),
            last.to_owned(),
            known.and_then(|e| e.icon.clone()),
        ));
    }
    picked.truncate(SERVERS);
    let mut servers = Vec::new();
    for (i, (name, address, icon)) in picked.iter().enumerate() {
        let file = format!("server-{i}.png");
        let png = icon
            .as_deref()
            .and_then(|b| horizon_client::skins::base64_decode(&b.replace('\n', "")));
        match png {
            Some(bytes) => std::fs::write(group.join(&file), bytes)?,
            None => {
                let _ = std::fs::remove_file(group.join(&file));
            }
        }
        servers.push(serde_json::json!({
            "name": name,
            "address": address,
            "link": horizon_ios::invite_link(address),
        }));
    }
    let data = serde_json::json!({
        "version": 1,
        "updated": unix(std::time::SystemTime::now()),
        "world": world_json,
        "continue": horizon_ios::CONTINUE_LINK,
        "servers": servers,
    });
    let temp = group.join("widget.json.tmp");
    std::fs::write(&temp, serde_json::to_vec_pretty(&data).unwrap_or_default())?;
    std::fs::rename(temp, group.join("widget.json"))
}
