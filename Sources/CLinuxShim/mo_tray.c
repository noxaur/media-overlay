#ifdef __linux__
#include "mo_tray.h"

#include <gio/gio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define ITEM_PATH "/StatusNotifierItem"
#define MENU_PATH "/MenuBar"
#define SEPARATOR_BASE 100000

static const char *SNI_XML =
    "<node><interface name='org.kde.StatusNotifierItem'>"
    "<property name='Category' type='s' access='read'/>"
    "<property name='Id' type='s' access='read'/>"
    "<property name='Title' type='s' access='read'/>"
    "<property name='Status' type='s' access='read'/>"
    "<property name='WindowId' type='i' access='read'/>"
    "<property name='IconName' type='s' access='read'/>"
    "<property name='IconPixmap' type='a(iiay)' access='read'/>"
    "<property name='OverlayIconName' type='s' access='read'/>"
    "<property name='AttentionIconName' type='s' access='read'/>"
    "<property name='ToolTip' type='(sa(iiay)ss)' access='read'/>"
    "<property name='ItemIsMenu' type='b' access='read'/>"
    "<property name='Menu' type='o' access='read'/>"
    "<method name='ContextMenu'><arg name='x' type='i' direction='in'/><arg name='y' type='i' direction='in'/></method>"
    "<method name='Activate'><arg name='x' type='i' direction='in'/><arg name='y' type='i' direction='in'/></method>"
    "<method name='SecondaryActivate'><arg name='x' type='i' direction='in'/><arg name='y' type='i' direction='in'/></method>"
    "<method name='Scroll'><arg name='delta' type='i' direction='in'/><arg name='orientation' type='s' direction='in'/></method>"
    "<signal name='NewTitle'/><signal name='NewIcon'/><signal name='NewAttentionIcon'/>"
    "<signal name='NewOverlayIcon'/><signal name='NewToolTip'/>"
    "<signal name='NewStatus'><arg name='status' type='s'/></signal>"
    "</interface></node>";

static const char *MENU_XML =
    "<node><interface name='com.canonical.dbusmenu'>"
    "<property name='Version' type='u' access='read'/>"
    "<property name='TextDirection' type='s' access='read'/>"
    "<property name='Status' type='s' access='read'/>"
    "<property name='IconThemePath' type='as' access='read'/>"
    "<method name='GetLayout'><arg type='i' name='parentId' direction='in'/><arg type='i' name='recursionDepth' direction='in'/>"
    "<arg type='as' name='propertyNames' direction='in'/><arg type='u' name='revision' direction='out'/>"
    "<arg type='(ia{sv}av)' name='layout' direction='out'/></method>"
    "<method name='GetGroupProperties'><arg type='ai' name='ids' direction='in'/><arg type='as' name='propertyNames' direction='in'/>"
    "<arg type='a(ia{sv})' name='properties' direction='out'/></method>"
    "<method name='GetProperty'><arg type='i' name='id' direction='in'/><arg type='s' name='name' direction='in'/>"
    "<arg type='v' name='value' direction='out'/></method>"
    "<method name='Event'><arg type='i' name='id' direction='in'/><arg type='s' name='eventId' direction='in'/>"
    "<arg type='v' name='data' direction='in'/><arg type='u' name='timestamp' direction='in'/></method>"
    "<method name='EventGroup'><arg type='a(isvu)' name='events' direction='in'/><arg type='ai' name='idErrors' direction='out'/></method>"
    "<method name='AboutToShow'><arg type='i' name='id' direction='in'/><arg type='b' name='needUpdate' direction='out'/></method>"
    "<method name='AboutToShowGroup'><arg type='ai' name='ids' direction='in'/><arg type='ai' name='updatesNeeded' direction='out'/>"
    "<arg type='ai' name='idErrors' direction='out'/></method>"
    "<signal name='ItemsPropertiesUpdated'><arg type='a(ia{sv})' name='updatedProps'/><arg type='a(ia{s})' name='removedProps'/></signal>"
    "<signal name='LayoutUpdated'><arg type='u' name='revision'/><arg type='i' name='parent'/></signal>"
    "<signal name='ItemActivationRequested'><arg type='i' name='id'/><arg type='u' name='timestamp'/></signal>"
    "</interface></node>";

typedef struct {
    int id;
    char *label;
    int enabled;
    int toggle;
    int separator;
} Row;

struct MoTray {
    MoTrayCallbacks cb;
    void *ctx;
    GDBusConnection *bus;
    GDBusNodeInfo *sni_info, *menu_info;
    guint sni_reg, menu_reg, own_id, watch_id;
    char *bus_name;
    char *id, *title, *status;
    char *tip_title, *tip_body;
    int icon_w, icon_h;
    GBytes *icon; // ARGB32, network byte order, not premultiplied
    Row *rows;
    int row_count;
    guint revision;
    int registered;
    /// Cancels a RegisterStatusNotifierItem call still in flight when the tray goes away.
    GCancellable *cancel;
};

// MARK: menu

static void free_rows(Row *rows, int count) {
    for (int i = 0; i < count; i++) g_free(rows[i].label);
    g_free(rows);
}

static GVariant *row_props(const Row *r) {
    GVariantBuilder b;
    g_variant_builder_init(&b, G_VARIANT_TYPE("a{sv}"));
    if (r->separator) {
        g_variant_builder_add(&b, "{sv}", "type", g_variant_new_string("separator"));
    } else {
        g_variant_builder_add(&b, "{sv}", "label", g_variant_new_string(r->label ? r->label : ""));
        g_variant_builder_add(&b, "{sv}", "enabled", g_variant_new_boolean(r->enabled));
        if (r->toggle >= 0) {
            g_variant_builder_add(&b, "{sv}", "toggle-type", g_variant_new_string("checkmark"));
            g_variant_builder_add(&b, "{sv}", "toggle-state", g_variant_new_int32(r->toggle));
        }
    }
    g_variant_builder_add(&b, "{sv}", "visible", g_variant_new_boolean(TRUE));
    return g_variant_builder_end(&b);
}

static GVariant *row_layout(const Row *r) {
    GVariant *kids = g_variant_new_array(G_VARIANT_TYPE_VARIANT, NULL, 0);
    return g_variant_new("(i@a{sv}@av)", r->id, row_props(r), kids);
}

static GVariant *root_layout(MoTray *t) {
    GVariantBuilder props, kids;
    g_variant_builder_init(&props, G_VARIANT_TYPE("a{sv}"));
    g_variant_builder_add(&props, "{sv}", "children-display", g_variant_new_string("submenu"));
    g_variant_builder_init(&kids, G_VARIANT_TYPE("av"));
    for (int i = 0; i < t->row_count; i++)
        g_variant_builder_add(&kids, "v", row_layout(&t->rows[i]));
    return g_variant_new("(ia{sv}av)", 0, &props, &kids);
}

static const Row *find_row(MoTray *t, int id) {
    for (int i = 0; i < t->row_count; i++)
        if (t->rows[i].id == id) return &t->rows[i];
    return NULL;
}

static void menu_event(MoTray *t, int id, const char *event) {
    if (strcmp(event, "clicked") == 0 && id > 0 && id < SEPARATOR_BASE && t->cb.menu_clicked)
        t->cb.menu_clicked(t->ctx, id);
}

static void menu_method(GDBusConnection *c, const gchar *sender, const gchar *path, const gchar *iface,
                        const gchar *method, GVariant *params, GDBusMethodInvocation *inv, gpointer data) {
    MoTray *t = data;
    if (strcmp(method, "GetLayout") == 0) {
        gint32 parent, depth;
        g_variant_get(params, "(ii^a&s)", &parent, &depth, NULL);
        if (parent == 0 && t->cb.menu_about_to_show) t->cb.menu_about_to_show(t->ctx);
        GVariant *layout;
        const Row *r = parent == 0 ? NULL : find_row(t, parent);
        if (parent != 0 && !r) {
            g_dbus_method_invocation_return_dbus_error(inv, "com.canonical.dbusmenu.Error", "no such item");
            return;
        }
        layout = r ? row_layout(r) : root_layout(t);
        g_dbus_method_invocation_return_value(inv, g_variant_new("(u@(ia{sv}av))", t->revision, layout));
    } else if (strcmp(method, "GetGroupProperties") == 0) {
        GVariantIter *ids;
        g_variant_get(params, "(ai^a&s)", &ids, NULL);
        GVariantBuilder b;
        g_variant_builder_init(&b, G_VARIANT_TYPE("a(ia{sv})"));
        gint32 id;
        int any = 0;
        while (g_variant_iter_loop(ids, "i", &id)) {
            const Row *r = find_row(t, id);
            if (r) { g_variant_builder_add(&b, "(i@a{sv})", id, row_props(r)); any = 1; }
        }
        // An empty id list means every item.
        if (!any && g_variant_iter_n_children(ids) == 0)
            for (int i = 0; i < t->row_count; i++)
                g_variant_builder_add(&b, "(i@a{sv})", t->rows[i].id, row_props(&t->rows[i]));
        g_variant_iter_free(ids);
        g_dbus_method_invocation_return_value(inv, g_variant_new("(a(ia{sv}))", &b));
    } else if (strcmp(method, "GetProperty") == 0) {
        gint32 id;
        const char *name;
        g_variant_get(params, "(i&s)", &id, &name);
        const Row *r = find_row(t, id);
        GVariant *props = r ? row_props(r) : NULL;
        GVariant *v = props ? g_variant_lookup_value(props, name, NULL) : NULL;
        if (props) g_variant_unref(g_variant_ref_sink(props));
        if (!v) {
            g_dbus_method_invocation_return_dbus_error(inv, "com.canonical.dbusmenu.Error", "no such property");
            return;
        }
        g_dbus_method_invocation_return_value(inv, g_variant_new("(v)", v));
    } else if (strcmp(method, "Event") == 0) {
        gint32 id;
        const char *event;
        g_variant_get(params, "(i&svu)", &id, &event, NULL, NULL);
        char *ev = g_strdup(event);
        // Reply first: the handler may rebuild the menu.
        g_dbus_method_invocation_return_value(inv, NULL);
        menu_event(t, id, ev);
        g_free(ev);
    } else if (strcmp(method, "EventGroup") == 0) {
        GVariantIter *events;
        g_variant_get(params, "(a(isvu))", &events);
        GArray *pending = g_array_new(FALSE, FALSE, sizeof(gint32));
        gint32 id;
        const char *event;
        GVariant *payload;
        guint32 ts;
        while (g_variant_iter_loop(events, "(i&svu)", &id, &event, &payload, &ts))
            if (strcmp(event, "clicked") == 0) g_array_append_val(pending, id);
        g_variant_iter_free(events);
        g_dbus_method_invocation_return_value(inv, g_variant_new("(@ai)", g_variant_new_array(G_VARIANT_TYPE_INT32, NULL, 0)));
        for (guint i = 0; i < pending->len; i++) menu_event(t, g_array_index(pending, gint32, i), "clicked");
        g_array_free(pending, TRUE);
    } else if (strcmp(method, "AboutToShow") == 0) {
        guint before = t->revision;
        if (t->cb.menu_about_to_show) t->cb.menu_about_to_show(t->ctx);
        g_dbus_method_invocation_return_value(inv, g_variant_new("(b)", t->revision != before));
    } else if (strcmp(method, "AboutToShowGroup") == 0) {
        if (t->cb.menu_about_to_show) t->cb.menu_about_to_show(t->ctx);
        GVariant *empty1 = g_variant_new_array(G_VARIANT_TYPE_INT32, NULL, 0);
        GVariant *empty2 = g_variant_new_array(G_VARIANT_TYPE_INT32, NULL, 0);
        g_dbus_method_invocation_return_value(inv, g_variant_new("(@ai@ai)", empty1, empty2));
    } else {
        g_dbus_method_invocation_return_dbus_error(inv, "org.freedesktop.DBus.Error.UnknownMethod", method);
    }
}

static GVariant *menu_property(GDBusConnection *c, const gchar *sender, const gchar *path, const gchar *iface,
                               const gchar *prop, GError **error, gpointer data) {
    if (strcmp(prop, "Version") == 0) return g_variant_new_uint32(3);
    if (strcmp(prop, "TextDirection") == 0) return g_variant_new_string("ltr");
    if (strcmp(prop, "Status") == 0) return g_variant_new_string("normal");
    if (strcmp(prop, "IconThemePath") == 0) return g_variant_new_strv(NULL, 0);
    return NULL;
}

// MARK: item

static GVariant *empty_pixmaps(void) { return g_variant_new_array(G_VARIANT_TYPE("(iiay)"), NULL, 0); }

static GVariant *icon_pixmaps(MoTray *t) {
    if (!t->icon) return empty_pixmaps();
    GVariant *bytes = g_variant_new_from_bytes(G_VARIANT_TYPE_BYTESTRING, t->icon, TRUE);
    GVariant *one = g_variant_new("(ii@ay)", t->icon_w, t->icon_h, bytes);
    return g_variant_new_array(G_VARIANT_TYPE("(iiay)"), &one, 1);
}

static void item_method(GDBusConnection *c, const gchar *sender, const gchar *path, const gchar *iface,
                        const gchar *method, GVariant *params, GDBusMethodInvocation *inv, gpointer data) {
    MoTray *t = data;
    g_dbus_method_invocation_return_value(inv, NULL);
    if (strcmp(method, "Activate") == 0 || strcmp(method, "SecondaryActivate") == 0) {
        gint32 x, y;
        g_variant_get(params, "(ii)", &x, &y);
        if (method[0] == 'A' && t->cb.activate) t->cb.activate(t->ctx, x, y);
        if (method[0] == 'S' && t->cb.secondary_activate) t->cb.secondary_activate(t->ctx, x, y);
    } else if (strcmp(method, "Scroll") == 0) {
        gint32 delta;
        const char *orientation;
        g_variant_get(params, "(i&s)", &delta, &orientation);
        if (t->cb.scroll) t->cb.scroll(t->ctx, delta, g_ascii_strcasecmp(orientation, "horizontal") == 0);
    }
    // ContextMenu: the host shows the dbusmenu itself.
}

static GVariant *item_property(GDBusConnection *c, const gchar *sender, const gchar *path, const gchar *iface,
                               const gchar *prop, GError **error, gpointer data) {
    MoTray *t = data;
    if (strcmp(prop, "Category") == 0) return g_variant_new_string("ApplicationStatus");
    if (strcmp(prop, "Id") == 0) return g_variant_new_string(t->id);
    if (strcmp(prop, "Title") == 0) return g_variant_new_string(t->title);
    if (strcmp(prop, "Status") == 0) return g_variant_new_string(t->status);
    if (strcmp(prop, "WindowId") == 0) return g_variant_new_int32(0);
    if (strcmp(prop, "IconName") == 0 || strcmp(prop, "OverlayIconName") == 0 || strcmp(prop, "AttentionIconName") == 0)
        return g_variant_new_string("");
    if (strcmp(prop, "IconPixmap") == 0) return icon_pixmaps(t);
    if (strcmp(prop, "ToolTip") == 0)
        return g_variant_new("(s@a(iiay)ss)", "", empty_pixmaps(), t->tip_title ? t->tip_title : t->title,
                             t->tip_body ? t->tip_body : "");
    if (strcmp(prop, "ItemIsMenu") == 0) return g_variant_new_boolean(FALSE);
    if (strcmp(prop, "Menu") == 0) return g_variant_new_object_path(MENU_PATH);
    return NULL;
}

static void emit(MoTray *t, const char *path, const char *iface, const char *signal, GVariant *args) {
    if (!t->bus) { if (args) g_variant_unref(g_variant_ref_sink(args)); return; }
    g_dbus_connection_emit_signal(t->bus, NULL, path, iface, signal, args, NULL);
}

// MARK: registration

static void registered_cb(GObject *source, GAsyncResult *res, gpointer data) {
    MoTray *t = data;
    GError *err = NULL;
    GVariant *ret = g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), res, &err);
    if (!ret && g_error_matches(err, G_IO_ERROR, G_IO_ERROR_CANCELLED)) {
        // mo_tray_free ran: `data` is gone.
        g_error_free(err);
        return;
    }
    if (ret) {
        g_variant_unref(ret);
        t->registered = 1;
        if (t->cb.host_changed) t->cb.host_changed(t->ctx, 1);
    } else {
        g_warning("media-overlay: tray registration failed: %s", err->message);
        g_error_free(err);
    }
}

static void watcher_appeared(GDBusConnection *c, const gchar *name, const gchar *owner, gpointer data) {
    MoTray *t = data;
    g_dbus_connection_call(c, "org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher",
                           "RegisterStatusNotifierItem", g_variant_new("(s)", t->bus_name), NULL,
                           G_DBUS_CALL_FLAGS_NONE, -1, t->cancel, registered_cb, t);
}

static void watcher_vanished(GDBusConnection *c, const gchar *name, gpointer data) {
    MoTray *t = data;
    int was = t->registered;
    t->registered = 0;
    if (was && t->cb.host_changed) t->cb.host_changed(t->ctx, 0);
}

static void name_acquired(GDBusConnection *c, const gchar *name, gpointer data) {
    MoTray *t = data;
    if (!t->watch_id)
        t->watch_id = g_bus_watch_name_on_connection(c, "org.kde.StatusNotifierWatcher", G_BUS_NAME_WATCHER_FLAGS_NONE,
                                                     watcher_appeared, watcher_vanished, t, NULL);
}

MoTray *mo_tray_new(const char *id, const char *title, MoTrayCallbacks callbacks, void *ctx) {
    static int counter = 0;
    GError *err = NULL;
    GDBusConnection *bus = g_bus_get_sync(G_BUS_TYPE_SESSION, NULL, &err);
    if (!bus) {
        g_warning("media-overlay: no session bus: %s", err->message);
        g_error_free(err);
        return NULL;
    }
    MoTray *t = g_new0(MoTray, 1);
    t->cb = callbacks;
    t->ctx = ctx;
    t->bus = bus;
    t->id = g_strdup(id);
    t->title = g_strdup(title);
    t->status = g_strdup("Active");
    t->revision = 1;
    t->cancel = g_cancellable_new();
    t->sni_info = g_dbus_node_info_new_for_xml(SNI_XML, NULL);
    t->menu_info = g_dbus_node_info_new_for_xml(MENU_XML, NULL);

    static const GDBusInterfaceVTable item_vt = {item_method, item_property, NULL, {0}};
    static const GDBusInterfaceVTable menu_vt = {menu_method, menu_property, NULL, {0}};
    t->sni_reg = g_dbus_connection_register_object(bus, ITEM_PATH, t->sni_info->interfaces[0], &item_vt, t, NULL, &err);
    if (!t->sni_reg) goto fail;
    t->menu_reg = g_dbus_connection_register_object(bus, MENU_PATH, t->menu_info->interfaces[0], &menu_vt, t, NULL, &err);
    if (!t->menu_reg) goto fail;

    t->bus_name = g_strdup_printf("org.kde.StatusNotifierItem-%d-%d", (int)getpid(), ++counter);
    t->own_id = g_bus_own_name_on_connection(bus, t->bus_name, G_BUS_NAME_OWNER_FLAGS_NONE, name_acquired, NULL, t, NULL);
    return t;

fail:
    g_warning("media-overlay: could not export the tray item: %s", err ? err->message : "?");
    if (err) g_error_free(err);
    mo_tray_free(t);
    return NULL;
}

void mo_tray_free(MoTray *t) {
    if (!t) return;
    if (t->cancel) { g_cancellable_cancel(t->cancel); g_object_unref(t->cancel); }
    if (t->watch_id) g_bus_unwatch_name(t->watch_id);
    if (t->own_id) g_bus_unown_name(t->own_id);
    if (t->sni_reg) g_dbus_connection_unregister_object(t->bus, t->sni_reg);
    if (t->menu_reg) g_dbus_connection_unregister_object(t->bus, t->menu_reg);
    if (t->sni_info) g_dbus_node_info_unref(t->sni_info);
    if (t->menu_info) g_dbus_node_info_unref(t->menu_info);
    if (t->icon) g_bytes_unref(t->icon);
    free_rows(t->rows, t->row_count);
    g_free(t->bus_name);
    g_free(t->id);
    g_free(t->title);
    g_free(t->status);
    g_free(t->tip_title);
    g_free(t->tip_body);
    if (t->bus) g_object_unref(t->bus);
    g_free(t);
}

// MARK: updates

void mo_tray_set_icon(MoTray *t, int w, int h, int stride, const uint8_t *argb) {
    if (!t || w <= 0 || h <= 0) return;
    guint8 *out = g_malloc((gsize)w * h * 4);
    for (int y = 0; y < h; y++) {
        const uint32_t *row = (const uint32_t *)(argb + (gsize)y * stride);
        for (int x = 0; x < w; x++) {
            uint32_t p = row[x];
            guint a = p >> 24, r = (p >> 16) & 0xFF, g = (p >> 8) & 0xFF, b = p & 0xFF;
            // Cairo premultiplies; the tray protocol wants straight alpha.
            if (a > 0 && a < 255) { r = r * 255 / a; g = g * 255 / a; b = b * 255 / a; }
            guint8 *o = out + ((gsize)y * w + x) * 4;
            o[0] = a; o[1] = r > 255 ? 255 : r; o[2] = g > 255 ? 255 : g; o[3] = b > 255 ? 255 : b;
        }
    }
    GBytes *bytes = g_bytes_new_take(out, (gsize)w * h * 4);
    if (t->icon && t->icon_w == w && t->icon_h == h && g_bytes_equal(t->icon, bytes)) {
        g_bytes_unref(bytes);
        return;
    }
    if (t->icon) g_bytes_unref(t->icon);
    t->icon = bytes;
    t->icon_w = w;
    t->icon_h = h;
    emit(t, ITEM_PATH, "org.kde.StatusNotifierItem", "NewIcon", NULL);
}

void mo_tray_set_tooltip(MoTray *t, const char *title, const char *body) {
    if (!t) return;
    if (g_strcmp0(title, t->tip_title) == 0 && g_strcmp0(body, t->tip_body) == 0) return;
    g_free(t->tip_title);
    g_free(t->tip_body);
    t->tip_title = g_strdup(title);
    t->tip_body = g_strdup(body);
    emit(t, ITEM_PATH, "org.kde.StatusNotifierItem", "NewToolTip", NULL);
}

void mo_tray_set_status(MoTray *t, const char *status) {
    if (!t || g_strcmp0(status, t->status) == 0) return;
    g_free(t->status);
    t->status = g_strdup(status);
    emit(t, ITEM_PATH, "org.kde.StatusNotifierItem", "NewStatus", g_variant_new("(s)", status));
}

void mo_tray_set_menu(MoTray *t, const MoMenuItem *items, int count) {
    if (!t) return;
    Row *rows = g_new0(Row, count > 0 ? count : 1);
    for (int i = 0; i < count; i++) {
        rows[i].separator = items[i].id <= 0;
        rows[i].id = rows[i].separator ? SEPARATOR_BASE + i : items[i].id;
        rows[i].label = g_strdup(items[i].label ? items[i].label : "");
        rows[i].enabled = items[i].enabled;
        rows[i].toggle = items[i].toggle;
    }
    int same = count == t->row_count;
    for (int i = 0; same && i < count; i++) {
        const Row *a = &rows[i], *b = &t->rows[i];
        same = a->id == b->id && a->separator == b->separator && a->enabled == b->enabled && a->toggle == b->toggle &&
               g_strcmp0(a->label, b->label) == 0;
    }
    if (same) { free_rows(rows, count); return; }
    free_rows(t->rows, t->row_count);
    t->rows = rows;
    t->row_count = count;
    t->revision++;
    emit(t, MENU_PATH, "com.canonical.dbusmenu", "LayoutUpdated", g_variant_new("(ui)", t->revision, 0));
}

int mo_tray_is_registered(MoTray *t) { return t && t->registered; }

int mo_tray_host_present(void) {
    GDBusConnection *bus = g_bus_get_sync(G_BUS_TYPE_SESSION, NULL, NULL);
    if (!bus) return 0;
    GVariant *ret = g_dbus_connection_call_sync(bus, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
                                                "NameHasOwner", g_variant_new("(s)", "org.kde.StatusNotifierWatcher"),
                                                G_VARIANT_TYPE("(b)"), G_DBUS_CALL_FLAGS_NONE, 500, NULL, NULL);
    gboolean owned = FALSE;
    if (ret) { g_variant_get(ret, "(b)", &owned); g_variant_unref(ret); }
    g_object_unref(bus);
    return owned ? 1 : 0;
}
#endif
