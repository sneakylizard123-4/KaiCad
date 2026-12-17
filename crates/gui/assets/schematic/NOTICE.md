# KiCad schematic editor artwork

The 88 PNG files in this directory are unmodified copies of KiCad's original
Schematic Editor toolbar icons. They are not KaiCad's code-drawn toolbar icons.

- Upstream: https://gitlab.com/kicad/code/kicad
- Source tree: `/home/sneak/vscode/kicad`
- Source commit: `d38a98fc410d3b9313ee909b34af0b4e4a60d0f8`
- Source directory: `resources/bitmaps_png/png`
- Toolbar definitions: `eeschema/toolbars_sch_editor.cpp`
- Action/icon definitions: `eeschema/tools/sch_actions.cpp` and
  `common/tool/actions.cpp`
- Artwork license: Creative Commons Attribution-ShareAlike 4.0 International
  (`CC-BY-SA-4.0`); see `LICENSE.CC-BY-SA-4.0`.
- Authors and attribution: see `KICAD-CREDITS`, copied from
  `resources/bitmaps_png/sources/CREDITS`.

Every `_dark_24.png` file is a 24 by 24 pixel dark-theme toolbar bitmap used by
the native top, left, or right Schematic Editor toolbar, except
`checked_ok_dark_24.png` and `edit_comp_value_dark_24.png`, which are the original
bitmaps for the native Finish and Edit Value actions. No raster image has been
cropped, recolored, resized or otherwise modified. Runtime sizing is equivalent
to KiCad's device-independent display scaling.

`cursor_dark_24.png` and `delete_cursor_dark_24.png` are ordinary toolbar PNGs
from the source directory above. No files from `resources/bitmaps_png/cursors`
and no editor application icon bundles are included.
