{ pkgs ? import <nixpkgs> {} }:

let
  guiLibraries = [
    pkgs.atk
    pkgs.cairo
    pkgs.dbus
    pkgs.gdk-pixbuf
    pkgs.glib
    pkgs.gtk3
    pkgs.libglvnd
    pkgs.libsoup_3
    pkgs.mesa
    pkgs.pango
    pkgs.webkitgtk_4_1
  ];
in
pkgs.mkShell {
  nativeBuildInputs = [
    pkgs.pkg-config
  ];

  buildInputs = guiLibraries;

  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath guiLibraries;
  LIBGL_ALWAYS_SOFTWARE = "1";
  WEBKIT_DISABLE_DMABUF_RENDERER = "1";
}
