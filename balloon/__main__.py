import sys


def check():
    try:
        import gi
    except ImportError:
        return "PyGObject is missing (Debian/Ubuntu: python3-gi, Fedora: python3-gobject)."
    for ns, ver in (("Gtk", "4.0"), ("Adw", "1"), ("Rsvg", "2.0"), ("Soup", "3.0")):
        try:
            gi.require_version(ns, ver)
            __import__("gi.repository." + ns)
        except (ValueError, ImportError):
            return f"{ns} {ver} introspection data is missing; see README.md for the packages."
    from gi.repository import Adw
    if (Adw.get_major_version(), Adw.get_minor_version()) < (1, 5):
        return "Sloppy Balloon needs libadwaita 1.5 or newer (GNOME 46+)."
    return None


if __name__ == "__main__":
    err = check()
    if err:
        sys.exit("balloon: " + err)
    from balloon.app import main
    sys.exit(main())
