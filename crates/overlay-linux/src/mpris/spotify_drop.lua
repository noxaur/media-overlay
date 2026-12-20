-- Spotify requests activation even when OpenUri came from a background player.
-- Reuse one rule across drops, and let Hyprland expire it even if the overlay exits.
local guard = _G.media_overlay_spotify_drop
if not guard then
    guard = {
        rule = hl.window_rule({
            name = "media-overlay-spotify-drop",
            match = { class = "(?i)^(spotify|com[.]spotify[.]client)$" },
            focus_on_activate = false,
            no_initial_focus = true,
            enabled = false,
        }),
    }
    _G.media_overlay_spotify_drop = guard
end
if guard.timer then guard.timer:set_enabled(false) end
guard.timer = hl.timer(function()
    guard.rule:set_enabled(false)
    guard.timer = nil
end, { timeout = timeout_ms, type = "oneshot" })
guard.rule:set_enabled(true)
