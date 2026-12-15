// gjs: load an HTML file in an offscreen WebKitGTK view, wait for window.__result, print it.
imports.gi.versions.Gtk = '3.0';
imports.gi.versions.WebKit2 = '4.1';
const { Gtk, WebKit2, GLib } = imports.gi;
Gtk.init(null);
const [, file, w] = ['', ARGV[0], ARGV[1] || '1280'];
const win = new Gtk.OffscreenWindow();
const view = new WebKit2.WebView();
view.get_settings().set_allow_file_access_from_file_urls(true);
view.set_size_request(parseInt(w), 900);
win.add(view);
win.show_all();
const loop = GLib.MainLoop.new(null, false);
let tries = 0;
const poll = () => {
  view.run_javascript('JSON.stringify(window.__result ?? null)', null, (v, res) => {
    const js = v.run_javascript_finish(res);
    const s = js.get_js_value().to_string();
    if (s !== 'null' || ++tries > 200) { print(s); loop.quit(); return; }
    GLib.timeout_add(GLib.PRIORITY_DEFAULT, 100, () => { poll(); return false; });
  });
};
view.connect('load-changed', (_v, ev) => { if (ev === WebKit2.LoadEvent.FINISHED) poll(); });
view.load_uri('file://' + file);
loop.run();
