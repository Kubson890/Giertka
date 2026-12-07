pub mod arena;
pub mod client;
pub mod config;
pub mod host;
pub mod protocol;
pub mod web;

pub use arena::ArenaServer;
pub use client::{
    ChatLine, MpAudioEvents, MpClient, MpConnStatus, ServerBrowser, ServerBrowserEntry,
};
pub use config::{MatchMode, ServerConfig};
pub use host::{
    default_host_data_dir, detect_lan_ip, HostMatchConfig, HostNetStatus, HostedServerHandle,
};
pub use protocol::{
    player_color_rgb, MatchState, RemotePlayerState, ServerInfo, DEFAULT_GAME_PORT,
    DEFAULT_HTTP_PORT, PLAYER_COLORS,
};

#[cfg(test)]
mod tests {
    use super::arena::ArenaServer;
    use super::config::{hash_bytes_fnv1a, MatchMode};
    use super::protocol::{
        decode_model_bundle, encode_model_bundle, ClientInputPacket, ClientMsg, MatchState,
        NetEventKind, ServerMsg, MAP_CHUNK_SIZE, MAX_CUSTOM_MODEL_BYTES, MODEL_CHUNK_SIZE,
        PROTOCOL_VERSION,
    };
    use crate::level::Level;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    fn temp_server_dir(suffix: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "giertka_srv_test_{}_{}",
            std::process::id(),
            suffix
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn arena_server_join_ping_map_transfer_and_frag_limit() {
        let dir = temp_server_dir("frag");
        let mut srv = ArenaServer::new(&dir, None).expect("init server");
        srv.config.mode = MatchMode::Instagib;
        srv.config.frag_limit = 1;

        let addr1 = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40001);
        let addr2 = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40002);

        // Ping test returns live server info
        let pong = srv.handle_packet(addr1, ClientMsg::Ping { nonce: 42 });
        assert_eq!(pong.len(), 1);
        match &pong[0].1 {
            ServerMsg::Pong { nonce, info } => {
                assert_eq!(*nonce, 42);
                assert_eq!(info.players, 0);
            }
            _ => panic!("expected Pong"),
        }

        // Player 1 and Player 2 join
        let w1 = srv.handle_packet(
            addr1,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "Alpha".to_string(),
                color_idx: 0,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );
        let (map_hash, total_bytes) = match &w1[0].1 {
            ServerMsg::Welcome {
                map_hash,
                total_map_bytes,
                ..
            } => (*map_hash, *total_map_bytes),
            _ => panic!("expected Welcome"),
        };
        let _w2 = srv.handle_packet(
            addr2,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "Bravo".to_string(),
                color_idx: 1,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );
        assert_eq!(srv.players.len(), 2);

        // Chunked UDP map download matches server bytes and deserializes cleanly
        let mut downloaded = Vec::new();
        let mut offset = 0;
        while offset < total_bytes {
            let chunks = srv.handle_packet(addr1, ClientMsg::RequestMapChunk { map_hash, offset });
            match &chunks[0].1 {
                ServerMsg::MapChunk { data, .. } => downloaded.extend_from_slice(data),
                _ => panic!("expected MapChunk"),
            }
            offset += MAP_CHUNK_SIZE;
        }
        assert_eq!(hash_bytes_fnv1a(&downloaded), map_hash);
        assert!(serde_json::from_slice::<Level>(&downloaded).is_ok());

        // Place Player 1 directly facing Player 2 and shoot Instagib Railgun -> 1 frag -> Intermission!
        let p2_center = srv.players.get(&2).unwrap().player.center;
        if let Some(p1) = srv.players.get_mut(&1) {
            p1.player.center = p2_center + glam::Vec3::new(0.0, 0.0, 4.0);
        }
        srv.handle_packet(
            addr1,
            ClientMsg::Input(ClientInputPacket {
                seq: 1,
                forward: 0.0,
                right: 0.0,
                jump_held: false,
                crouch_held: false,
                yaw: 0.0, // looking along -Z toward Player 2
                pitch: 0.0,
                weapon: 3,
                firing: true,
                reload: false,
                dash: false,
                use_pressed: false,
            }),
        );

        let snaps = srv.tick(1.0 / 60.0);
        assert_eq!(snaps.len(), 2);
        assert_eq!(srv.players.get(&1).unwrap().frags, 1);
        assert!(!srv.players.get(&2).unwrap().alive);
        assert_eq!(srv.match_state, MatchState::Intermission);
        assert!(srv
            .recent_events
            .iter()
            .any(|(_, e)| matches!(e.kind, NetEventKind::KillFeed { .. })));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn arena_server_upload_map_validation_and_config_persist() {
        let dir = temp_server_dir("upload_cfg");
        let mut srv = ArenaServer::new(&dir, None).expect("init server");

        // Invalid JSON is rejected
        assert!(srv.save_uploaded_map("bad.json", b"{not valid}").is_err());

        // Valid custom map is accepted, switchable, and emits MapChanged event
        let mut custom = Level::empty("Kosmiczna Arena");
        custom.add_block([-12.0, -1.0, -12.0], [12.0, 0.0, 12.0], 0, 1, 0);
        custom.player_spawn = [0.0, 0.2, 5.0];
        let json = serde_json::to_vec(&custom).unwrap();
        let info = srv.save_uploaded_map("kosmos.json", &json).expect("upload custom map");
        assert_eq!(info.filename, "kosmos.json");
        assert_eq!(info.level_name, "Kosmiczna Arena");

        srv.switch_map("kosmos.json").expect("switch map");
        assert_eq!(srv.level.name, "Kosmiczna Arena");
        assert!(srv
            .recent_events
            .iter()
            .any(|(_, e)| matches!(e.kind, NetEventKind::MapChanged { .. })));

        let mut cfg = srv.config.clone();
        cfg.frag_limit = 35;
        cfg.gravity_scale = 0.75;
        srv.apply_config(cfg).expect("apply config");

        let reloaded = ArenaServer::new(&dir, None).expect("reload server");
        assert_eq!(reloaded.config.frag_limit, 35);
        assert!((reloaded.config.gravity_scale - 0.75).abs() < 1e-4);
        assert_eq!(reloaded.config.active_map, "kosmos.json");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_player_third_person_weapon_and_reload_sync_and_mesh() {
        let dir = temp_server_dir("reload_3p");
        let mut srv = ArenaServer::new(&dir, None).expect("init server");
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40010);
        let _ = srv.handle_packet(
            addr,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "Gunner".to_string(),
                color_idx: 2,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );
        // Unlock RocketLauncher and drain 1 rocket so reload is allowed, then queue reload
        if let Some(p) = srv.players.get_mut(&1) {
            p.unlocked_weapons[2] = true;
            p.reserve[2] = 6;
            p.clips[2] = 1;
        }
        srv.handle_packet(
            addr,
            ClientMsg::Input(ClientInputPacket {
                seq: 1,
                forward: 0.0,
                right: 0.0,
                jump_held: false,
                crouch_held: false,
                yaw: 0.4,
                pitch: 0.1,
                weapon: 2, // RocketLauncher
                firing: false,
                reload: true,
                dash: false,
                use_pressed: false,
            }),
        );

        // Tick halfway through RocketLauncher reload (1.40s)
        let mut last_snap = None;
        for _ in 0..35 {
            let pkts = srv.tick(1.0 / 60.0);
            if let Some((_, ServerMsg::Snapshot(s))) = pkts.into_iter().next() {
                last_snap = Some(s);
            }
        }
        let snap = last_snap.expect("snapshot expected");
        let rp = &snap.players[0];
        assert!(
            rp.reload_frac > 0.25 && rp.reload_frac < 0.75,
            "expected mid-reload fraction, got {}",
            rp.reload_frac
        );

        // Verify detailed 3rd-person gladiator + RocketLauncher + reload mag mesh builds cleanly
        let mut viewer = super::client::MpClient::connect(
            "127.0.0.1:27960",
            "Viewer".to_string(),
            0,
            false,
        )
        .expect("dummy client socket");
        viewer.player_id = 99;
        viewer.remote_players = snap.players;
        let (verts, idx) = viewer.build_dynamic_mesh();
        assert!(verts.len() > 250 && !idx.is_empty());
        // With RocketLauncher GLB loaded, 3rd-person gladiator + launcher geometry exceeds 1800 verts
        if std::path::Path::new("assets/guns/rocket_laucnher.glb").exists() {
            assert!(
                verts.len() >= 1800 && idx.len() >= 5000,
                "expected 3rd-person player + RocketLauncher GLB mesh, got {} verts / {} idx",
                verts.len(),
                idx.len()
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn custom_model_bundle_sync_and_server_toggle_10mb_limit() {
        let dir = temp_server_dir("custom_models");
        let mut srv = ArenaServer::new(&dir, None).expect("init server");
        assert!(srv.config.allow_custom_models);

        // Enforce 10 MB limit on bundle creation
        let oversized = vec![0u8; MAX_CUSTOM_MODEL_BYTES + 1];
        assert!(encode_model_bundle(&oversized, b"{}").is_err());

        // Minimal valid GLB header + JSON for protocol test
        let mut glb = Vec::new();
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&28u32.to_le_bytes());
        glb.extend_from_slice(&8u32.to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(b"{}      ");
        let bundle = encode_model_bundle(&glb, b"{\"target_height\":1.85}").unwrap();
        let m_hash = hash_bytes_fnv1a(&bundle);

        let a1 = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40021);
        let a2 = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40022);

        // Joining with unknown custom model requests upload from client
        let join1 = srv.handle_packet(
            a1,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "Modder".to_string(),
                color_idx: 0,
                model_hash: m_hash,
                model_name: "knight.glb".to_string(),
                model_bytes: bundle.len(),
            },
        );
        assert!(join1.iter().any(|(_, m)| matches!(
            m,
            ServerMsg::RequestModelUpload { model_hash } if *model_hash == m_hash
        )));

        // Upload model chunks -> server saves & assigns hash
        let chunks: Vec<_> = bundle.chunks(MODEL_CHUNK_SIZE).collect();
        for (ci, ch) in chunks.iter().enumerate() {
            srv.handle_packet(
                a1,
                ClientMsg::ModelUploadChunk {
                    model_hash: m_hash,
                    model_name: "knight.glb".to_string(),
                    offset: ci * MODEL_CHUNK_SIZE,
                    total_len: bundle.len(),
                    data: ch.to_vec(),
                },
            );
        }
        assert!(srv.custom_models.contains_key(&m_hash));
        assert_eq!(srv.players.get(&1).unwrap().model_hash, m_hash);

        // Player 2 joins & downloads Player 1's custom model chunks
        let _ = srv.handle_packet(
            a2,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "Guest".to_string(),
                color_idx: 1,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );
        let snaps = srv.tick(1.0 / 60.0);
        let guest_snap = snaps
            .iter()
            .find_map(|(addr, m)| match m {
                ServerMsg::Snapshot(s) if *addr == a2 => Some(s),
                _ => None,
            })
            .unwrap();
        assert!(guest_snap.allow_custom_models);
        assert!(guest_snap
            .players
            .iter()
            .any(|p| p.id == 1 && p.model_hash == m_hash));

        let dl_pkts = srv.handle_packet(
            a2,
            ClientMsg::RequestModelChunk {
                model_hash: m_hash,
                offset: 0,
            },
        );
        match &dl_pkts[0].1 {
            ServerMsg::ModelChunk {
                model_hash,
                data,
                total_len,
                ..
            } => {
                assert_eq!(*model_hash, m_hash);
                assert_eq!(*total_len, bundle.len());
                assert!(decode_model_bundle(data).is_ok());
            }
            _ => panic!("expected ModelChunk"),
        }

        // Disabling custom models in server config immediately strips hashes from snapshots and blocks downloads
        let mut cfg = srv.config.clone();
        cfg.allow_custom_models = false;
        srv.apply_config(cfg).unwrap();
        let blocked_dl = srv.handle_packet(
            a2,
            ClientMsg::RequestModelChunk {
                model_hash: m_hash,
                offset: 0,
            },
        );
        assert!(blocked_dl.is_empty());
        let snaps_off = srv.tick(1.0 / 60.0);
        if let ServerMsg::Snapshot(s) = &snaps_off[0].1 {
            assert!(!s.allow_custom_models);
            assert!(s.players.iter().all(|p| p.model_hash == 0));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rounds_per_map_rotation_advances_rounds_then_switches_map() {
        let dir = temp_server_dir("rounds_rot");
        let mut srv = ArenaServer::new(&dir, None).expect("init server");
        srv.config.rounds_per_map = 2;
        srv.config.active_map = "arena.json".to_string();
        srv.config.map_rotation = vec!["arena.json".to_string(), "citadel.json".to_string()];
        assert_eq!(srv.current_round, 1);

        // End Round 1 via Intermission -> advances to Round 2 on same map!
        srv.match_state = MatchState::Intermission;
        srv.intermission_timer = 0.05;
        let _ = srv.tick(0.1);
        assert_eq!(srv.config.active_map, "arena.json");
        assert_eq!(srv.current_round, 2);

        // End Round 2 via Intermission -> rotates to citadel.json and resets to Round 1!
        srv.match_state = MatchState::Intermission;
        srv.intermission_timer = 0.05;
        let _ = srv.tick(0.1);
        assert_eq!(srv.config.active_map, "citadel.json");
        assert_eq!(srv.current_round, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn suicide_never_drops_frags_below_zero_and_weapon_spawners_unlock_respawn() {
        let dir = temp_server_dir("frag_floor_weap");
        let mut srv = ArenaServer::new(&dir, None).expect("init server");
        srv.config.pickup_respawn_secs = 3.0;
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40033);
        let _ = srv.handle_packet(
            addr,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "Tester".to_string(),
                color_idx: 0,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );
        // Spawn starts with Shotgun ONLY
        {
            let p = srv.players.get(&1).unwrap();
            assert_eq!(p.frags, 0);
            assert_eq!(p.unlocked_weapons, [true, false, false, false]);
        }

        // Environmental / self death at 0 frags MUST keep frags >= 0 (no -1!)
        srv.apply_damage_to_player(1, None, 999, glam::Vec3::ZERO, "Toksyny");
        assert_eq!(srv.players.get(&1).unwrap().frags, 0);
        assert_eq!(srv.players.get(&1).unwrap().deaths, 1);

        // Respawn and collect Railgun weapon spawner, then wait for spawner to regenerate
        srv.players.get_mut(&1).unwrap().respawn_timer = 0.01;
        let _ = srv.tick(0.05);
        let ppos = srv.players.get(&1).unwrap().player.center;
        srv.pickups.push(super::arena::ArenaPickupState {
            kind: crate::level::PickupKind::WeaponRailgun,
            position: ppos - glam::Vec3::Y * 0.4,
            active: true,
            respawn_timer: 0.0,
        });
        let p_idx = srv.pickups.len() - 1;
        let _ = srv.tick(0.05);
        assert!(srv.players.get(&1).unwrap().unlocked_weapons[3]);
        assert!(!srv.pickups[p_idx].active);
        // Move player away from spawner (toward arena center) before waiting for regeneration
        let dir_x = if ppos.x >= 0.0 { -1.0 } else { 1.0 };
        srv.players.get_mut(&1).unwrap().player.center += glam::Vec3::new(dir_x * 6.0, 0.0, 0.0);
        for _ in 0..70 {
            let _ = srv.tick(0.05);
        }
        assert!(srv.pickups[p_idx].active);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn destructible_barrels_chain_explode_in_arena_server() {
        let dir = temp_server_dir("destr_barrels");
        let mut srv = ArenaServer::new(&dir, None).expect("init server");
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40041);
        let _ = srv.handle_packet(
            addr,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "Boomer".to_string(),
                color_idx: 0,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );
        srv.level_blocks_static = vec![crate::level::Block::new(
            1,
            [-20.0, -1.0, -20.0],
            [20.0, 0.0, 20.0],
            0,
            0,
            0,
        )];
        srv.movers.clear();
        srv.enemies.clear();
        {
            let p = srv.players.get_mut(&1).unwrap();
            p.player.center = glam::Vec3::new(0.0, 0.95, 0.0);
        }
        let eye = srv.players.get(&1).unwrap().player.eye_position();
        srv.destructibles.clear();
        srv.destructibles.push(crate::game::DestructibleRuntime {
            def: crate::level::DestructibleSpawn {
                id: 1,
                position: [0.0, 0.0, -3.0],
                kind: crate::level::DestructibleKind::Barrel,
            },
            hp: 10,
            alive: true,
            hit_flash: 0.0,
        });
        srv.destructibles.push(crate::game::DestructibleRuntime {
            def: crate::level::DestructibleSpawn {
                id: 2,
                position: [1.5, 0.0, -3.0],
                kind: crate::level::DestructibleKind::Barrel,
            },
            hp: 25,
            alive: true,
            hit_flash: 0.0,
        });
        srv.destructibles.push(crate::game::DestructibleRuntime {
            def: crate::level::DestructibleSpawn {
                id: 3,
                position: [-1.5, 0.0, -3.0],
                kind: crate::level::DestructibleKind::Crate,
            },
            hp: 25,
            alive: true,
            hit_flash: 0.0,
        });

        let target = srv.destructibles[0].center();
        let dy = target.y - eye.y;
        let dz = (eye.z - target.z).max(0.1);
        let pitch = dy.atan2(dz);

        // Aim directly at barrel #1 center and fire Shotgun
        let _ = srv.handle_packet(
            addr,
            ClientMsg::Input(ClientInputPacket {
                seq: 1,
                forward: 0.0,
                right: 0.0,
                jump_held: false,
                crouch_held: false,
                yaw: 0.0,
                pitch,
                weapon: 0,
                firing: true,
                reload: false,
                dash: false,
                use_pressed: false,
            }),
        );
        let pkts = srv.tick(0.05);
        assert!(srv.destructibles.iter().all(|d| !d.alive));
        let snap = pkts
            .iter()
            .find_map(|(_, m)| match m {
                ServerMsg::Snapshot(s) => Some(s),
                _ => None,
            })
            .expect("snapshot emitted");
        assert_eq!(snap.destructibles_alive, vec![false, false, false]);
        assert!(snap
            .events
            .iter()
            .any(|ev| matches!(ev.kind, NetEventKind::Explosion { .. })));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn incomplete_model_upload_requests_missing_chunks_and_recovers() {
        let dir = temp_server_dir("model_retry");
        let mut srv = ArenaServer::new(&dir, None).expect("init server");
        let json_chunk_len: u32 = 2400;
        let mut glb = Vec::new();
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(20 + json_chunk_len).to_le_bytes());
        glb.extend_from_slice(&json_chunk_len.to_le_bytes());
        glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
        glb.extend_from_slice(b"{}");
        glb.resize((20 + json_chunk_len) as usize, b' ');

        let bundle = encode_model_bundle(&glb, b"{\"target_height\":1.85}").unwrap();
        let m_hash = hash_bytes_fnv1a(&bundle);
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40042);

        let _ = srv.handle_packet(
            addr,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "Uploader".to_string(),
                color_idx: 1,
                model_hash: m_hash,
                model_name: "hero.glb".to_string(),
                model_bytes: bundle.len(),
            },
        );

        let chunks: Vec<_> = bundle.chunks(MODEL_CHUNK_SIZE).collect();
        assert!(chunks.len() >= 3);
        // Simulate WAN UDP loss of chunk #1
        for (ci, ch) in chunks.iter().enumerate() {
            if ci == 1 {
                continue;
            }
            let _ = srv.handle_packet(
                addr,
                ClientMsg::ModelUploadChunk {
                    model_hash: m_hash,
                    model_name: "hero.glb".to_string(),
                    offset: ci * MODEL_CHUNK_SIZE,
                    total_len: bundle.len(),
                    data: ch.to_vec(),
                },
            );
        }
        assert_eq!(srv.players.get(&1).unwrap().model_hash, 0);

        let mut requested_missing = Vec::new();
        for _ in 0..4 {
            for (_, msg) in srv.tick(0.1) {
                if let ServerMsg::RequestModelUploadChunks {
                    model_hash,
                    offsets,
                } = msg
                {
                    if model_hash == m_hash {
                        requested_missing.extend(offsets);
                    }
                }
            }
        }
        assert!(requested_missing.contains(&MODEL_CHUNK_SIZE));

        // Client resends the missing chunk
        let _ = srv.handle_packet(
            addr,
            ClientMsg::ModelUploadChunk {
                model_hash: m_hash,
                model_name: "hero.glb".to_string(),
                offset: MODEL_CHUNK_SIZE,
                total_len: bundle.len(),
                data: chunks[1].to_vec(),
            },
        );
        assert!(srv.custom_models.contains_key(&m_hash));
        assert_eq!(srv.players.get(&1).unwrap().model_hash, m_hash);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enemies_chase_attack_and_die_on_arena_server() {
        let dir = temp_server_dir("arena_enemies");
        let mut srv = ArenaServer::new(&dir, None).expect("init server");
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 40043);
        let _ = srv.handle_packet(
            addr,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "Slayer".to_string(),
                color_idx: 0,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );
        srv.level_blocks_static = vec![crate::level::Block::new(
            1,
            [-20.0, -1.0, -20.0],
            [20.0, 0.0, 20.0],
            0,
            0,
            0,
        )];
        srv.movers.clear();
        srv.destructibles.clear();
        srv.enemies = vec![crate::game::EnemyRuntime {
            id: 1,
            kind: crate::level::EnemyKind::Grunt,
            position: glam::Vec3::new(0.0, 0.0, -4.0),
            velocity: glam::Vec3::ZERO,
            knockback: glam::Vec3::ZERO,
            yaw: 0.0,
            hp: 20,
            ai_state: crate::game::EnemyAiState::Patrol,
            patrol_origin: glam::Vec3::new(0.0, 0.0, -4.0),
            patrol_dir: 1.0,
            attack_cooldown: 0.05,
            attack_anim_timer: 0.0,
            hit_flash: 0.0,
            walk_phase: 0.0,
            alive: true,
            emerge_progress: 1.0,
            in_liquid_tex: None,
            liquid_surface_y: 0.0,
            ripple_timer: 0.0,
        }];
        {
            let p = srv.players.get_mut(&1).unwrap();
            p.player.center = glam::Vec3::new(0.0, 0.95, 0.0);
        }

        // Tick -> enemy acquires LOS, enters Chase, and fires a bolt
        let _ = srv.tick(0.08);
        assert_eq!(srv.enemies[0].ai_state, crate::game::EnemyAiState::Chase);
        assert!(srv.projectiles.iter().any(|pr| pr.kind == 2));

        // Player aims directly at enemy center with Shotgun and kills it
        let eye = srv.players.get(&1).unwrap().player.eye_position();
        let target = srv.enemies[0].center();
        let diff = target - eye;
        let horiz = glam::Vec2::new(diff.x, diff.z).length().max(0.1);
        let yaw = diff.x.atan2(-diff.z);
        let pitch = diff.y.atan2(horiz);
        let _ = srv.handle_packet(
            addr,
            ClientMsg::Input(ClientInputPacket {
                seq: 1,
                forward: 0.0,
                right: 0.0,
                jump_held: false,
                crouch_held: false,
                yaw,
                pitch,
                weapon: 0,
                firing: true,
                reload: false,
                dash: false,
                use_pressed: false,
            }),
        );
        let pkts = srv.tick(0.05);
        assert!(!srv.enemies[0].alive);
        assert!(srv.players.get(&1).unwrap().frags >= 1);
        let snap = pkts
            .iter()
            .find_map(|(_, m)| match m {
                ServerMsg::Snapshot(s) => Some(s),
                _ => None,
            })
            .expect("snapshot");
        assert_eq!(snap.enemies.len(), 1);
        assert!(!snap.enemies[0].alive);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn player_and_server_console_chat_events_broadcast_in_snapshots() {
        let dir = temp_server_dir("chat");
        let mut srv = ArenaServer::new(&dir, None).unwrap();
        let addr1: SocketAddr = "127.0.0.1:41501".parse().unwrap();
        let _ = srv.handle_packet(
            addr1,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "Ranger".to_string(),
                color_idx: 1,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );
        let _ = srv.handle_packet(
            addr1,
            ClientMsg::Chat {
                text: "Hej na arenie!".to_string(),
            },
        );
        assert!(srv.broadcast_chat("SERWER", "Restart mapy za minutę", None, true));
        assert!(!srv.broadcast_chat("SERWER", "   \n ", None, true));

        let pkts = srv.tick(0.05);
        let snap = pkts
            .iter()
            .find_map(|(_, m)| match m {
                ServerMsg::Snapshot(s) => Some(s),
                _ => None,
            })
            .expect("snapshot");
        assert!(snap.events.iter().any(|ev| matches!(
            &ev.kind,
            NetEventKind::Chat { sender, text, color_idx: Some(1), is_server: false }
            if sender == "Ranger" && text == "Hej na arenie!"
        )));
        assert!(snap.events.iter().any(|ev| matches!(
            &ev.kind,
            NetEventKind::Chat { sender, text, color_idx: None, is_server: true }
            if sender == "SERWER" && text == "Restart mapy za minutę"
        )));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multiple_player_spawns_distribute_players_without_stacking() {
        let dir = temp_server_dir("multi_spawns");
        let maps_dir = dir.join("maps");
        std::fs::create_dir_all(&maps_dir).unwrap();
        let mut custom = crate::level::Level::empty("multi_spawns");
        custom.add_block([-30.0, -1.0, -30.0], [30.0, 0.0, 30.0], 0, 0, 0);
        custom.player_spawn = [-15.0, 0.5, 0.0];
        custom.player_yaw = 0.0;
        let id2 = custom.alloc_id();
        custom.player_spawns.push(crate::level::PlayerSpawnPoint {
            id: id2,
            position: [15.0, 0.5, 0.0],
            yaw: std::f32::consts::PI,
            team: 0,
        });
        custom.save_to_file(&maps_dir.join("arena.json")).unwrap();

        let mut srv = ArenaServer::new(&dir, None).unwrap();
        let addr1: SocketAddr = "127.0.0.1:41601".parse().unwrap();
        let addr2: SocketAddr = "127.0.0.1:41602".parse().unwrap();
        let _ = srv.handle_packet(
            addr1,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "P1".to_string(),
                color_idx: 0,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );
        let _ = srv.handle_packet(
            addr2,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "P2".to_string(),
                color_idx: 1,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );

        let positions: Vec<glam::Vec3> = srv.players.values().map(|p| p.player.center).collect();
        assert_eq!(positions.len(), 2);
        assert!(
            positions[0].distance(positions[1]) > 20.0,
            "second player should spawn on distant extra spawn point, got {:?}",
            positions
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tdm_blocks_friendly_fire_and_drops_backpack_on_death() {
        let dir = temp_server_dir("tdm_backpack");
        let mut srv = ArenaServer::new(&dir, None).unwrap();
        let mut cfg = srv.config.clone();
        cfg.mode = MatchMode::TeamDeathmatch;
        srv.apply_config(cfg).unwrap();

        let addrs: [SocketAddr; 3] = [
            "127.0.0.1:41701".parse().unwrap(),
            "127.0.0.1:41702".parse().unwrap(),
            "127.0.0.1:41703".parse().unwrap(),
        ];
        for (i, addr) in addrs.iter().enumerate() {
            let _ = srv.handle_packet(
                *addr,
                ClientMsg::Join {
                    protocol: PROTOCOL_VERSION,
                    name: format!("Player{i}"),
                    color_idx: i as u8,
                    model_hash: 0,
                    model_name: String::new(),
                    model_bytes: 0,
                },
            );
        }
        // Teams balance: Player0 -> 1, Player1 -> 2, Player2 -> 1
        let p0 = *srv.addr_to_id.get(&addrs[0]).unwrap();
        let p1 = *srv.addr_to_id.get(&addrs[1]).unwrap();
        let p2 = *srv.addr_to_id.get(&addrs[2]).unwrap();
        assert_eq!(srv.players[&p0].team, 1);
        assert_eq!(srv.players[&p1].team, 2);
        assert_eq!(srv.players[&p2].team, 1);

        // Friendly fire p0 -> p2 must deal 0 damage
        let hp_before = srv.players[&p2].hp;
        srv.apply_damage_to_player(p2, Some(p0), 60, glam::Vec3::ZERO, "Railgun");
        assert_eq!(srv.players[&p2].hp, hp_before);

        // Enemy kill p0 -> p1 drops a backpack, scores team 1, and tracks killed_by_id
        srv.apply_damage_to_player(p1, Some(p0), 250, glam::Vec3::ZERO, "Railgun");
        assert!(!srv.players[&p1].alive);
        assert_eq!(srv.players[&p1].killed_by_id, Some(p0));
        assert_eq!(srv.team_scores[0], 1);
        assert_eq!(srv.backpacks.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ctf_flag_pickup_capture_and_bot_voting_work() {
        let dir = temp_server_dir("ctf_bots_vote");
        let maps_dir = dir.join("maps");
        std::fs::create_dir_all(&maps_dir).unwrap();
        for m in ["arena.json", "citadel.json", "dm_alt.json"] {
            let mut lvl = crate::level::Level::empty(m);
            lvl.add_block([-25.0, -1.0, -25.0], [25.0, 0.0, 25.0], 0, 0, 0);
            lvl.player_spawn = [-10.0, 0.5, 0.0];
            let sid2 = lvl.alloc_id();
            lvl.player_spawns.push(crate::level::PlayerSpawnPoint {
                id: sid2,
                position: [10.0, 0.5, 0.0],
                yaw: 0.0,
                team: 2,
            });
            let f1 = lvl.alloc_id();
            lvl.flags.push(crate::level::FlagSpawn {
                id: f1,
                team: 1,
                position: [-12.0, 0.5, 0.0],
            });
            let f2 = lvl.alloc_id();
            lvl.flags.push(crate::level::FlagSpawn {
                id: f2,
                team: 2,
                position: [12.0, 0.5, 0.0],
            });
            lvl.save_to_file(&maps_dir.join(m)).unwrap();
        }

        let mut srv = ArenaServer::new(&dir, None).unwrap();
        let mut cfg = srv.config.clone();
        cfg.mode = MatchMode::CaptureTheFlag;
        cfg.frag_limit = 5;
        cfg.bot_count = 3;
        cfg.rounds_per_map = 1;
        cfg.map_rotation = vec![
            "arena.json".to_string(),
            "citadel.json".to_string(),
            "dm_alt.json".to_string(),
        ];
        srv.apply_config(cfg).unwrap();

        // 3 arena bots spawned automatically with weaker starter stats (75 HP, 0 AP)
        assert_eq!(srv.players.values().filter(|p| p.is_bot).count(), 3);
        assert!(srv
            .players
            .values()
            .filter(|p| p.is_bot)
            .all(|b| b.hp == 75 && b.armor == 0));
        #[cfg(feature = "client")]
        {
            let p1 = crate::level::glb::ensure_named_model_loaded("player.glb");
            let p2 = crate::level::glb::ensure_named_model_loaded("player2.glb");
            assert!(p1.is_some() && p2.is_some() && p1 != p2);
        }
        assert_eq!(srv.flags.len(), 2);

        // Human joins team 1 (if needed, force team 1 to test deterministic capture)
        let addr: SocketAddr = "127.0.0.1:41750".parse().unwrap();
        let _ = srv.handle_packet(
            addr,
            ClientMsg::Join {
                protocol: PROTOCOL_VERSION,
                name: "CapTester".to_string(),
                color_idx: 0,
                model_hash: 0,
                model_name: String::new(),
                model_bytes: 0,
            },
        );
        let hid = *srv.addr_to_id.get(&addr).unwrap();
        if let Some(hp) = srv.players.get_mut(&hid) {
            hp.team = 1;
            hp.alive = true;
            hp.player.center = glam::Vec3::new(12.0, 0.8, 0.0); // stand on blue flag
        }
        // Step 1 tick: pick up blue flag
        let _ = srv.tick(1.0 / 60.0);
        assert!(srv.flags.iter().any(|f| f.team == 2 && f.carrier_id == Some(hid)));

        // Return to red pedestal and cap! (frag_limit=5 triggers Intermission via tick!)
        if let Some(hp) = srv.players.get_mut(&hid) {
            hp.player.center = glam::Vec3::new(-12.0, 0.8, 0.0);
        }
        if let Some(red_flag) = srv.flags.iter_mut().find(|f| f.team == 1) {
            red_flag.at_base = true;
            red_flag.carrier_id = None;
            red_flag.pos = red_flag.base_pos;
        }
        let _ = srv.tick(1.0 / 60.0);
        assert!(srv.team_scores[0] >= 5);
        assert_eq!(srv.match_state, MatchState::Intermission);
        assert!(!srv.vote_candidates.is_empty());

        // Vote for the last map option and let intermission finish naturally
        let vote_target_idx = srv.vote_candidates.len() - 1;
        let expected_file = srv.vote_candidates[vote_target_idx].0.clone();
        let _ = srv.handle_packet(
            addr,
            ClientMsg::VoteMap {
                option_idx: vote_target_idx as u8,
            },
        );
        assert_eq!(srv.players[&hid].my_vote, Some(vote_target_idx as u8));
        for _ in 0..12 {
            let _ = srv.tick(1.0);
        }
        assert_eq!(srv.match_state, MatchState::Playing);
        assert_eq!(srv.config.active_map, expected_file);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
