// A StatusNotifierItem (the freedesktop/KDE tray protocol) with a com.canonical.dbusmenu menu.
// Waybar, the Omarchy shell (Quickshell), KDE and most GNOME tray extensions show these.
#pragma once
#ifdef __linux__
#include <stdint.h>

typedef struct MoTray MoTray;

typedef struct {
    /// Left click. x and y are what the host passed, often 0.
    void (*activate)(void *ctx, int x, int y);
    /// Middle click.
    void (*secondary_activate)(void *ctx, int x, int y);
    void (*scroll)(void *ctx, int delta, int horizontal);
    /// The host is about to show the menu: refresh it with mo_tray_set_menu now.
    void (*menu_about_to_show)(void *ctx);
    /// A menu row was chosen.
    void (*menu_clicked)(void *ctx, int id);
    /// The tray host (StatusNotifierWatcher) appeared (1) or went away (0).
    void (*host_changed)(void *ctx, int present);
} MoTrayCallbacks;

typedef struct {
    /// Above 0. Rows with id <= 0 are separators.
    int id;
    const char *label;
    int enabled;
    /// -1: not a toggle, 0: unchecked, 1: checked.
    int toggle;
} MoMenuItem;

/// Owns a bus name, exports the item and registers with the watcher whenever one is on the bus.
MoTray *mo_tray_new(const char *id, const char *title, MoTrayCallbacks callbacks, void *ctx);
void mo_tray_free(MoTray *tray);

/// ARGB32 pixels in host order (Cairo's CAIRO_FORMAT_ARGB32), `stride` bytes per row, premultiplied.
void mo_tray_set_icon(MoTray *tray, int width, int height, int stride, const uint8_t *argb);
void mo_tray_set_tooltip(MoTray *tray, const char *title, const char *body);
/// "Active" or "Passive" (hosts may hide passive items).
void mo_tray_set_status(MoTray *tray, const char *status);
/// Replaces the whole (flat) menu.
void mo_tray_set_menu(MoTray *tray, const MoMenuItem *items, int count);
/// 1 once a watcher has accepted the item.
int mo_tray_is_registered(MoTray *tray);
/// 1 when a StatusNotifierWatcher (a tray host) owns its name on the session bus.
int mo_tray_host_present(void);
#endif
