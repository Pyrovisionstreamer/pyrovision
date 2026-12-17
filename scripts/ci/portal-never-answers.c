// A stand-in org.freedesktop.portal.Desktop for scripts/ci/engine-stop-test.sh: a portal that
// takes every ScreenCast and RemoteDesktop request and never answers it, as a portal whose
// dialog nobody clicks. CreateSession, SelectSources, SelectDevices and Start return a Request
// object path at once, as the real portal does, and never send its Response signal. Each call
// is one line on stdout, so the test can show the engine reached the portal. Owns the name on
// the session bus of its environment (dbus-run-session), never another. C with GIO because the
// engine's CI image has GLib but no Python GObject bindings.
//   cc -o portal-never-answers portal-never-answers.c $(pkg-config --cflags --libs gio-2.0)
//   portal-never-answers        runs until SIGTERM or SIGINT; exits 1 if it cannot own the name
// PORTAL_GRANT_WHILE=<file> in the environment: while that file exists, every request is granted
// 100 ms after its call (Response code 0, as a portal whose dialog was accepted at once or that
// had a restore token): CreateSession gives a session handle, Start one 1280x720 monitor stream
// (PipeWire node 42), and OpenPipeWireRemote a descriptor of /dev/null, which no PipeWire answers.
// That is enough for the engine's display list, so it starts with capture = portal and a stream
// can begin; once the file is gone, requests are never answered again
// (scripts/ci/engine-session-stop-test.sh).
#include <gio/gio.h>
#include <gio/gunixfdlist.h>
#include <glib-unix.h>
#include <fcntl.h>
#include <unistd.h>
#include <stdio.h>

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
  "</node>";

static GMainLoop *loop;
static int exit_code;

// The Request path the real portal returns: .../request/<sender without ':' and '.'s as '_'>/<handle_token>
static gchar *request_path(const gchar *sender, GVariant *options) {
  const gchar *token = "stub";
  if (options) {
    g_variant_lookup(options, "handle_token", "&s", &token);
  }
  g_autofree gchar *who = g_strdup(sender[0] == ':' ? sender + 1 : sender);
  g_strdelimit(who, ".", '_');
  return g_strdup_printf("/org/freedesktop/portal/desktop/request/%s/%s", who, token);
}

// A granted request's Response, sent from the main loop 100 ms after its call: the engine
// subscribes to the Request's Response only once the call has returned
struct grant {
  GDBusConnection *connection;
  gchar *sender;
  gchar *path;
  GVariant *results;
};

static gboolean send_grant(gpointer user_data) {
  struct grant *g = user_data;
  g_dbus_connection_emit_signal(g->connection, g->sender, g->path, "org.freedesktop.portal.Request", "Response", g_variant_new("(u@a{sv})", 0u, g->results), NULL);
  g_object_unref(g->connection);
  g_free(g->sender);
  g_free(g->path);
  g_free(g);
  return G_SOURCE_REMOVE;
}

static void grant_later(GDBusConnection *connection, const gchar *sender, const gchar *path, const gchar *method_name, GVariant *options) {
  GVariantBuilder results;
  g_variant_builder_init(&results, G_VARIANT_TYPE("a{sv}"));
  if (g_str_equal(method_name, "CreateSession")) {
    const gchar *token = "stub";
    if (options) {
      g_variant_lookup(options, "session_handle_token", "&s", &token);
    }
    g_autofree gchar *who = g_strdup(sender[0] == ':' ? sender + 1 : sender);
    g_strdelimit(who, ".", '_');
    g_autofree gchar *session = g_strdup_printf("/org/freedesktop/portal/desktop/session/%s/%s", who, token);
    g_variant_builder_add(&results, "{sv}", "session_handle", g_variant_new_string(session));
  } else if (g_str_equal(method_name, "Start")) {
    GVariantBuilder props;
    g_variant_builder_init(&props, G_VARIANT_TYPE("a{sv}"));
    g_variant_builder_add(&props, "{sv}", "size", g_variant_new("(ii)", 1280, 720));
    g_variant_builder_add(&props, "{sv}", "position", g_variant_new("(ii)", 0, 0));
    GVariantBuilder streams;
    g_variant_builder_init(&streams, G_VARIANT_TYPE("a(ua{sv})"));
    g_variant_builder_add(&streams, "(u@a{sv})", 42u, g_variant_builder_end(&props));
    g_variant_builder_add(&results, "{sv}", "streams", g_variant_builder_end(&streams));
  }
  struct grant *g = g_new0(struct grant, 1);
  g->connection = g_object_ref(connection);
  g->sender = g_strdup(sender);
  g->path = g_strdup(path);
  g->results = g_variant_builder_end(&results);
  g_timeout_add(100, send_grant, g);
}

static void on_call(GDBusConnection *connection, const gchar *sender, const gchar *object_path, const gchar *interface_name, const gchar *method_name, GVariant *parameters, GDBusMethodInvocation *invocation, gpointer user_data) {
  (void) object_path;
  (void) user_data;
  const char *grant_while = g_getenv("PORTAL_GRANT_WHILE");
  gboolean granting = grant_while && g_file_test(grant_while, G_FILE_TEST_EXISTS);
  if (g_str_equal(method_name, "OpenPipeWireRemote")) {
    // A descriptor nothing answers on: the engine's PipeWire connection fails, its display list does not
    int fd = open("/dev/null", O_RDWR | O_CLOEXEC);
    g_autoptr(GUnixFDList) fds = g_unix_fd_list_new_from_array(&fd, 1);
    printf("call %s.%s -> /dev/null\n", interface_name, method_name);
    fflush(stdout);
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
  g_autofree gchar *path = request_path(sender, options);
  printf("call %s.%s -> %s (%s)\n", interface_name, method_name, path, granting ? "granted" : "never answered");
  fflush(stdout);
  g_dbus_method_invocation_return_value(invocation, g_variant_new("(o)", path));
  if (granting) {
    grant_later(connection, sender, path, method_name, options);
  }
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
  GDBusNodeInfo *info = user_data;
  for (GDBusInterfaceInfo **i = info->interfaces; *i; i++) {
    g_autoptr(GError) err = NULL;
    if (!g_dbus_connection_register_object(connection, "/org/freedesktop/portal/desktop", *i, &vtable, NULL, NULL, &err)) {
      printf("register %s failed: %s\n", (*i)->name, err->message);
      exit_code = 1;
      g_main_loop_quit(loop);
      return;
    }
  }
}

static void on_name(GDBusConnection *connection, const gchar *name, gpointer user_data) {
  (void) connection;
  (void) user_data;
  printf("owns %s\n", name);
  fflush(stdout);
}

static void on_lost(GDBusConnection *connection, const gchar *name, gpointer user_data) {
  (void) connection;
  (void) user_data;
  printf("cannot own %s\n", name);
  exit_code = 1;
  g_main_loop_quit(loop);
}

static gboolean on_signal(gpointer user_data) {
  (void) user_data;
  g_main_loop_quit(loop);
  return G_SOURCE_REMOVE;
}

int main(void) {
  g_autoptr(GError) err = NULL;
  GDBusNodeInfo *info = g_dbus_node_info_new_for_xml(xml, &err);
  if (!info) {
    printf("bad interface XML: %s\n", err->message);
    return 1;
  }
  loop = g_main_loop_new(NULL, FALSE);
  g_unix_signal_add(SIGTERM, on_signal, NULL);
  g_unix_signal_add(SIGINT, on_signal, NULL);
  guint owner = g_bus_own_name(G_BUS_TYPE_SESSION, "org.freedesktop.portal.Desktop", G_BUS_NAME_OWNER_FLAGS_DO_NOT_QUEUE, on_bus, on_name, on_lost, info, NULL);
  g_main_loop_run(loop);
  g_bus_unown_name(owner);
  g_dbus_node_info_unref(info);
  g_main_loop_unref(loop);
  return exit_code;
}
