// A stand-in org.freedesktop.portal.Desktop for scripts/ci/engine-portal-token-test.sh: a portal
// that keeps one restore token the way xdg-desktop-portal 1.20.3 does
// (src/xdp-session-persistence.c, xdp_session_persistence_replace_restore_token_with_data and
// xdp_session_persistence_generate_and_save_restore_token):
// - a request that names the stored token (RemoteDesktop.SelectDevices, or ScreenCast.SelectSources
//   with persist_mode) deletes it from the store at once and keeps it on the session;
// - Start of such a session answers after PORTAL_RESTORE_MS (default 30) with one stream and the
//   SAME token, and stores it again; for the token PORTAL_NO_STREAMS_FOR it answers with no stream
//   (its saved monitors are gone: a layout change, Sunshine #6112) and stores it again all the same;
// - Start of any other session shows "the dialog": it answers after PORTAL_DIALOG_MS (default
//   1000; 0: never, a dialog nobody answers) with one stream and a NEW token, and stores that;
// - Request.Close and Session.Close take a pending Start down without an answer, so nothing is
//   stored again (as a dropped request on the real portal).
// - the store keeps the session type that made its token (PORTAL_STORE.kind: remote-desktop, the
//   default, or screencast), as the portal keeps a table per type: a token named in a session of
//   the other type is unknown there (the permission granted in a ScreenCast-only session does not
//   restore a RemoteDesktop one);
// - PORTAL_LOCKED_MS (default 0: never) plays GNOME's lock screen for that long after the start:
//   org.gnome.ScreenSaver.GetActive answers true, RemoteDesktop.CreateSession answers 2 (Mutter's
//   "Session creation inhibited"), and a ScreenCast session's dialog shows only after the unlock
//   (xdg-desktop-portal-gnome 48 makes its Mutter session only in Start). With
//   PORTAL_LOCKED_SCREENCAST=refuse, ScreenCast.CreateSession answers 2 as well.
// - PORTAL_INHIBITED_MS (default 0): RemoteDesktop.CreateSession answers 2 for that long after the
//   start even when GetActive already answers false (Shell lifting its capture inhibit late);
// - PORTAL_NO_REMOTE_DESKTOP=1: no RemoteDesktop interface (xdg-desktop-portal exports it only when
//   a backend implements it, as xdg-desktop-portal-wlr does not): its calls get the D-Bus error;
// - PORTAL_REFUSE_SELECT_DEVICES=1: RemoteDesktop.SelectDevices answers 2 (a portal that has
//   RemoteDesktop and refuses it).
// The store is the file PORTAL_STORE (one line: the token, or empty). Every event is one line on
// stdout ("call", "store", "restore", "dialog", "answer", "closed", "locked"); tokens appear only
// as a short hash. Owns its names on the session bus of its environment (dbus-run-session), never
// another.
// C with GIO because the engine's CI image has GLib but no Python GObject bindings.
//   cc -o portal-token-store portal-token-store.c $(pkg-config --cflags --libs gio-2.0)
//   PORTAL_STORE=<file> portal-token-store     runs until SIGTERM or SIGINT; exit 1 without the name
#include <gio/gio.h>
#include <gio/gunixfdlist.h>
#include <glib-unix.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static const char *xml =
  "<node>"
  " <interface name='org.freedesktop.portal.ScreenCast'>"
  "  <method name='CreateSession'><arg type='a{sv}' direction='in'/><arg type='o' direction='out'/></method>"
  "  <method name='SelectSources'><arg type='o' direction='in'/><arg type='a{sv}' direction='in'/><arg type='o' direction='out'/></method>"
  "  <method name='Start'><arg type='o' direction='in'/><arg type='s' direction='in'/><arg type='a{sv}' direction='in'/><arg type='o' direction='out'/></method>"
  "  <method name='OpenPipeWireRemote'><arg type='o' direction='in'/><arg type='a{sv}' direction='in'/><arg type='h' direction='out'/></method>"
  "  <property name='AvailableSourceTypes' type='u' access='read'/>"
  "  <property name='AvailableCursorModes' type='u' access='read'/>"
  "  <property name='version' type='u' access='read'/>"
  " </interface>"
  " <interface name='org.freedesktop.portal.RemoteDesktop'>"
  "  <method name='CreateSession'><arg type='a{sv}' direction='in'/><arg type='o' direction='out'/></method>"
  "  <method name='SelectDevices'><arg type='o' direction='in'/><arg type='a{sv}' direction='in'/><arg type='o' direction='out'/></method>"
  "  <method name='Start'><arg type='o' direction='in'/><arg type='s' direction='in'/><arg type='a{sv}' direction='in'/><arg type='o' direction='out'/></method>"
  "  <property name='AvailableDeviceTypes' type='u' access='read'/>"
  "  <property name='version' type='u' access='read'/>"
  " </interface>"
  " <interface name='org.freedesktop.portal.Session'>"
  "  <method name='Close'/>"
  "  <property name='version' type='u' access='read'/>"
  " </interface>"
  " <interface name='org.freedesktop.portal.Request'>"
  "  <method name='Close'/>"
  " </interface>"
  " <interface name='org.gnome.ScreenSaver'>"
  "  <method name='GetActive'><arg type='b' direction='out'/></method>"
  " </interface>"
  "</node>";

static GMainLoop *loop;
static int exit_code;
static GDBusNodeInfo *info;
static GHashTable *sessions;  // session path -> struct session
static GHashTable *requests;  // pending Start's request path -> struct session (borrowed)

struct session {
  gchar *path;
  gboolean screencast;  // a ScreenCast-only session (else RemoteDesktop)
  gchar *restoring;  // the token a request named and the store held, or NULL
  guint start_timer;  // a pending Start's answer
  gchar *start_request;
  gchar *sender;
  GDBusConnection *connection;
};

static const gchar *store_path(void) {
  const gchar *path = g_getenv("PORTAL_STORE");
  return path ? path : "portal-store.txt";
}

static gchar *store_read(void) {
  gchar *contents = NULL;
  if (!g_file_get_contents(store_path(), &contents, NULL, NULL)) {
    return g_strdup("");
  }
  g_strchomp(contents);
  return contents;
}

static void store_write(const gchar *token) {
  g_file_set_contents(store_path(), token, -1, NULL);
}

static const char *kind_name(gboolean screencast) {
  return screencast ? "screencast" : "remote-desktop";
}

// The session type of the stored token: PORTAL_STORE.kind, remote-desktop when there is none
static gboolean store_kind_screencast(void) {
  g_autofree gchar *path = g_strconcat(store_path(), ".kind", NULL);
  g_autofree gchar *contents = NULL;
  if (!g_file_get_contents(path, &contents, NULL, NULL)) {
    return FALSE;
  }
  g_strchomp(contents);
  return g_str_equal(contents, "screencast");
}

static void store_kind_write(gboolean screencast) {
  g_autofree gchar *path = g_strconcat(store_path(), ".kind", NULL);
  g_file_set_contents(path, kind_name(screencast), -1, NULL);
}

static guint delay_ms(const char *name, guint fallback) {
  const char *value = g_getenv(name);
  return value && *value ? (guint) strtoul(value, NULL, 10) : fallback;
}

static gint64 started_ms;

// The time left of a span that starts with the stand-in (0: over)
static guint ms_left(const char *name) {
  gint64 end = started_ms + delay_ms(name, 0);
  gint64 now = g_get_monotonic_time() / 1000;
  return now < end ? (guint) (end - now) : 0;
}

// The lock screen's time left (0: unlocked)
static guint locked_ms_left(void) {
  return ms_left("PORTAL_LOCKED_MS");
}

static void say(const char *format, ...) G_GNUC_PRINTF(1, 2);

static void say(const char *format, ...) {
  va_list args;
  va_start(args, format);
  g_autofree gchar *text = g_strdup_vprintf(format, args);
  va_end(args);
  printf("%" G_GINT64_FORMAT " %s\n", g_get_monotonic_time() / 1000, text);
  fflush(stdout);
}

// A short hash, so a log names a token without showing it
static guint token_hash(const gchar *token) {
  return token ? g_str_hash(token) % 100000 : 0;
}

static gchar *object_path(const char *kind, const gchar *sender, const gchar *token) {
  g_autofree gchar *who = g_strdup(sender[0] == ':' ? sender + 1 : sender);
  g_strdelimit(who, ".", '_');
  return g_strdup_printf("/org/freedesktop/portal/desktop/%s/%s/%s", kind, who, token);
}

static const GDBusInterfaceVTable *vtable_ptr;

static void export_object(GDBusConnection *connection, const gchar *path, const char *interface_name) {
  GDBusInterfaceInfo *interface_info = g_dbus_node_info_lookup_interface(info, interface_name);
  // Fails harmlessly when a path is exported twice (the same handle_token again)
  g_dbus_connection_register_object(connection, path, interface_info, vtable_ptr, NULL, NULL, NULL);
}

static void respond(GDBusConnection *connection, const gchar *sender, const gchar *request, guint code, GVariant *results) {
  g_dbus_connection_emit_signal(connection, sender, request, "org.freedesktop.portal.Request", "Response", g_variant_new("(u@a{sv})", code, results), NULL);
}

// Answers of the quick requests come 10 ms after their call, as the real portal's do
struct later {
  GDBusConnection *connection;
  gchar *sender;
  gchar *request;
  GVariant *results;
};

static gboolean send_later(gpointer user_data) {
  struct later *l = user_data;
  respond(l->connection, l->sender, l->request, 0, l->results);
  g_object_unref(l->connection);
  g_free(l->sender);
  g_free(l->request);
  g_free(l);
  return G_SOURCE_REMOVE;
}

static void answer_later(GDBusConnection *connection, const gchar *sender, const gchar *request, GVariant *results) {
  struct later *l = g_new0(struct later, 1);
  l->connection = g_object_ref(connection);
  l->sender = g_strdup(sender);
  l->request = g_strdup(request);
  l->results = results;
  g_timeout_add(10, send_later, l);
}

static GVariant *streams_variant(gboolean none) {
  GVariantBuilder streams;
  g_variant_builder_init(&streams, G_VARIANT_TYPE("a(ua{sv})"));
  if (!none) {
    GVariantBuilder props;
    g_variant_builder_init(&props, G_VARIANT_TYPE("a{sv}"));
    g_variant_builder_add(&props, "{sv}", "size", g_variant_new("(ii)", 1280, 720));
    g_variant_builder_add(&props, "{sv}", "position", g_variant_new("(ii)", 0, 0));
    g_variant_builder_add(&streams, "(u@a{sv})", 42u, g_variant_builder_end(&props));
  }
  return g_variant_builder_end(&streams);
}

static gboolean finish_start(gpointer user_data) {
  struct session *s = user_data;
  s->start_timer = 0;
  gboolean restored = s->restoring != NULL;
  gboolean none = restored && g_strcmp0(g_getenv("PORTAL_NO_STREAMS_FOR"), s->restoring) == 0;
  g_autofree gchar *token = restored ? g_strdup(s->restoring) : g_uuid_string_random();
  store_write(token);
  store_kind_write(s->screencast);
  say("store set %05u (%s, %s)", token_hash(token), restored ? "restored token kept" : "new token from the dialog", kind_name(s->screencast));
  GVariantBuilder results;
  g_variant_builder_init(&results, G_VARIANT_TYPE("a{sv}"));
  g_variant_builder_add(&results, "{sv}", "streams", streams_variant(none));
  g_variant_builder_add(&results, "{sv}", "restore_token", g_variant_new_string(token));
  say("answer Start %s: %s", s->start_request, none ? "no streams" : "one stream");
  respond(s->connection, s->sender, s->start_request, 0, g_variant_builder_end(&results));
  g_hash_table_remove(requests, s->start_request);
  g_clear_pointer(&s->start_request, g_free);
  return G_SOURCE_REMOVE;
}

static void cancel_start(struct session *s, const char *why) {
  if (s->start_timer) {
    g_source_remove(s->start_timer);
    s->start_timer = 0;
    say("closed Start %s without an answer (%s): nothing stored", s->start_request, why);
  }
  if (s->start_request) {
    g_hash_table_remove(requests, s->start_request);
    g_clear_pointer(&s->start_request, g_free);
  }
}

// The request names a token: the store loses it now, the session keeps it if it was the stored one
static void take_token(struct session *s, GVariant *options, const char *method) {
  const gchar *token = NULL;
  if (!options || !g_variant_lookup(options, "restore_token", "&s", &token)) {
    return;
  }
  g_autofree gchar *stored = store_read();
  if (*stored && g_str_equal(stored, token) && store_kind_screencast() != s->screencast) {
    say("restore %s names a token of the other session type %05u (stored for %s, asked for %s): unknown here, ignored",
        method, token_hash(token), kind_name(store_kind_screencast()), kind_name(s->screencast));
  } else if (*stored && g_str_equal(stored, token)) {
    store_write("");
    g_free(s->restoring);
    s->restoring = g_strdup(token);
    say("restore %s names the stored token %05u: deleted from the store until Start succeeds", method, token_hash(token));
  } else {
    say("restore %s names an unknown token %05u: ignored", method, token_hash(token));
  }
}

static void on_call(GDBusConnection *connection, const gchar *sender, const gchar *path, const gchar *interface_name, const gchar *method_name, GVariant *parameters, GDBusMethodInvocation *invocation, gpointer user_data) {
  (void) user_data;
  if (g_str_equal(interface_name, "org.gnome.ScreenSaver")) {
    guint left = locked_ms_left();
    say("call org.gnome.ScreenSaver.GetActive -> %s", left ? "true" : "false");
    g_dbus_method_invocation_return_value(invocation, g_variant_new("(b)", left != 0));
    return;
  }
  if (g_str_equal(method_name, "Close")) {
    say("call %s.Close %s", interface_name, path);
    if (g_str_equal(interface_name, "org.freedesktop.portal.Request")) {
      struct session *s = g_hash_table_lookup(requests, path);
      if (s) {
        cancel_start(s, "Request.Close");
      }
    } else {
      struct session *s = g_hash_table_lookup(sessions, path);
      if (s) {
        cancel_start(s, "Session.Close");
        g_clear_pointer(&s->restoring, g_free);
      }
    }
    g_dbus_method_invocation_return_value(invocation, NULL);
    return;
  }
  if (g_str_equal(method_name, "OpenPipeWireRemote")) {
    int fd = open("/dev/null", O_RDWR | O_CLOEXEC);
    g_autoptr(GUnixFDList) fds = g_unix_fd_list_new_from_array(&fd, 1);
    say("call %s.%s -> /dev/null", interface_name, method_name);
    g_dbus_method_invocation_return_value_with_unix_fd_list(invocation, g_variant_new("(h)", 0), fds);
    return;
  }
  g_autoptr(GVariant) options = NULL;
  gsize n = g_variant_n_children(parameters);
  if (n > 0) {
    options = g_variant_get_child_value(parameters, n - 1);
    if (!g_variant_is_of_type(options, G_VARIANT_TYPE("a{sv}"))) {
      g_clear_pointer(&options, g_variant_unref);
    }
  }
  const gchar *handle_token = "stub";
  if (options) {
    g_variant_lookup(options, "handle_token", "&s", &handle_token);
  }
  g_autofree gchar *request = object_path("request", sender, handle_token);
  say("call %s.%s -> %s", interface_name, method_name, request);
  export_object(connection, request, "org.freedesktop.portal.Request");
  g_dbus_method_invocation_return_value(invocation, g_variant_new("(o)", request));

  GVariantBuilder results;
  g_variant_builder_init(&results, G_VARIANT_TYPE("a{sv}"));
  if (g_str_equal(method_name, "CreateSession")) {
    gboolean screencast = g_str_equal(interface_name, "org.freedesktop.portal.ScreenCast");
    if (locked_ms_left() && (!screencast || g_strcmp0(g_getenv("PORTAL_LOCKED_SCREENCAST"), "refuse") == 0)) {
      say("locked: %s CreateSession refused with 2 (Session creation inhibited)", kind_name(screencast));
      respond(connection, sender, request, 2, g_variant_builder_end(&results));
      return;
    }
    if (!screencast && ms_left("PORTAL_INHIBITED_MS")) {
      say("inhibited: remote-desktop CreateSession refused with 2 (the lock screen is gone, the inhibit not yet)");
      respond(connection, sender, request, 2, g_variant_builder_end(&results));
      return;
    }
    const gchar *session_token = "stub";
    if (options) {
      g_variant_lookup(options, "session_handle_token", "&s", &session_token);
    }
    struct session *s = g_new0(struct session, 1);
    s->screencast = screencast;
    s->path = object_path("session", sender, session_token);
    s->sender = g_strdup(sender);
    s->connection = g_object_ref(connection);
    g_hash_table_replace(sessions, s->path, s);
    export_object(connection, s->path, "org.freedesktop.portal.Session");
    g_variant_builder_add(&results, "{sv}", "session_handle", g_variant_new_string(s->path));
    answer_later(connection, sender, request, g_variant_builder_end(&results));
    return;
  }
  const gchar *session_path = NULL;
  g_variant_get_child(parameters, 0, "&o", &session_path);
  struct session *s = g_hash_table_lookup(sessions, session_path);
  if (!s) {
    say("error %s for an unknown session %s", method_name, session_path);
    respond(connection, sender, request, 2, g_variant_builder_end(&results));
    return;
  }
  if (g_str_equal(method_name, "SelectDevices")) {
    if (g_strcmp0(g_getenv("PORTAL_REFUSE_SELECT_DEVICES"), "1") == 0) {
      say("refused: SelectDevices answered 2");
      respond(connection, sender, request, 2, g_variant_builder_end(&results));
      return;
    }
    take_token(s, options, "SelectDevices");
  } else if (g_str_equal(method_name, "SelectSources")) {
    guint32 persist = 0;
    if (options && g_variant_lookup(options, "persist_mode", "u", &persist) && persist != 0) {
      take_token(s, options, "SelectSources");
    }
  } else if (g_str_equal(method_name, "Start")) {
    g_variant_builder_clear(&results);
    cancel_start(s, "a new Start");
    s->start_request = g_strdup(request);
    g_hash_table_replace(requests, s->start_request, s);
    if (s->restoring) {
      say("restore Start of %s answers in %u ms (no dialog)", s->path, delay_ms("PORTAL_RESTORE_MS", 30));
      s->start_timer = g_timeout_add(delay_ms("PORTAL_RESTORE_MS", 30), finish_start, s);
    } else {
      guint wait = delay_ms("PORTAL_DIALOG_MS", 1000);
      // The lock screen hides the dialog: it can be answered only after the unlock
      guint locked = locked_ms_left();
      say("dialog shown for %s (%s, answered %s%s)", s->path, kind_name(s->screencast), wait ? "after a while" : "never",
          locked ? " after the unlock" : "");
      if (wait) {
        s->start_timer = g_timeout_add(locked + wait, finish_start, s);
      }
    }
    return;
  }
  answer_later(connection, sender, request, g_variant_builder_end(&results));
}

static GVariant *on_get(GDBusConnection *connection, const gchar *sender, const gchar *object_path, const gchar *interface_name, const gchar *property_name, GError **error, gpointer user_data) {
  (void) connection;
  (void) sender;
  (void) object_path;
  (void) error;
  (void) user_data;
  // xdg-desktop-portal's values: monitor and window sources (1 | 2), hidden, embedded and
  // metadata cursors (1 | 2 | 4), keyboard and pointer (1 | 2); ScreenCast 5, RemoteDesktop 2
  gboolean screencast = g_str_equal(interface_name, "org.freedesktop.portal.ScreenCast");
  if (g_str_equal(property_name, "version")) {
    return g_variant_new_uint32(screencast ? 5 : 2);
  }
  if (g_str_equal(property_name, "AvailableCursorModes")) {
    return g_variant_new_uint32(7);
  }
  return g_variant_new_uint32(3);
}

static const GDBusInterfaceVTable vtable = {on_call, on_get, NULL, {0}};

static void on_bus(GDBusConnection *connection, const gchar *name, gpointer user_data) {
  (void) name;
  (void) user_data;
  const char *names[] = {"org.freedesktop.portal.ScreenCast", "org.freedesktop.portal.RemoteDesktop"};
  gsize count = g_strcmp0(g_getenv("PORTAL_NO_REMOTE_DESKTOP"), "1") == 0 ? 1 : G_N_ELEMENTS(names);
  for (gsize i = 0; i < count; i++) {
    export_object(connection, "/org/freedesktop/portal/desktop", names[i]);
  }
  if (delay_ms("PORTAL_LOCKED_MS", 0)) {
    export_object(connection, "/org/gnome/ScreenSaver", "org.gnome.ScreenSaver");
  }
}

static void on_name(GDBusConnection *connection, const gchar *name, gpointer user_data) {
  (void) connection;
  (void) user_data;
  g_autofree gchar *stored = store_read();
  say("owns %s; store %s", name, *stored ? "holds a token" : "is empty");
}

static void on_name_lost(GDBusConnection *connection, const gchar *name, gpointer user_data) {
  (void) connection;
  (void) user_data;
  say("lost %s", name);
  exit_code = 1;
  g_main_loop_quit(loop);
}

static gboolean on_signal(gpointer user_data) {
  (void) user_data;
  g_main_loop_quit(loop);
  return G_SOURCE_REMOVE;
}

int main(void) {
  vtable_ptr = &vtable;
  info = g_dbus_node_info_new_for_xml(xml, NULL);
  sessions = g_hash_table_new(g_str_hash, g_str_equal);
  requests = g_hash_table_new(g_str_hash, g_str_equal);
  loop = g_main_loop_new(NULL, FALSE);
  started_ms = g_get_monotonic_time() / 1000;
  g_unix_signal_add(SIGTERM, on_signal, NULL);
  g_unix_signal_add(SIGINT, on_signal, NULL);
  // GNOME Shell's name, only when a lock screen is played (the engine asks it whether the screen is
  // locked); asked for first, so it is owned when the portal's name is
  guint shell = 0;
  if (delay_ms("PORTAL_LOCKED_MS", 0)) {
    shell = g_bus_own_name(G_BUS_TYPE_SESSION, "org.gnome.ScreenSaver", G_BUS_NAME_OWNER_FLAGS_DO_NOT_QUEUE, NULL, NULL, on_name_lost, NULL, NULL);
  }
  guint owner = g_bus_own_name(G_BUS_TYPE_SESSION, "org.freedesktop.portal.Desktop", G_BUS_NAME_OWNER_FLAGS_DO_NOT_QUEUE, on_bus, on_name, on_name_lost, NULL, NULL);
  g_main_loop_run(loop);
  if (shell) {
    g_bus_unown_name(shell);
  }
  g_bus_unown_name(owner);
  return exit_code;
}
