# Development

The app is written in Rust, its interface in plain JavaScript. The one Python file, `reader/src/blender_export.py`, runs
inside Blender, which takes nothing else.

```
npm --prefix app test                           # interface
cargo test --manifest-path app/src-tauri/Cargo.toml   # window; also for engine and explorer
cargo tools reader --test                       # nutfinder-reader with all file formats, needed by the next two
cargo test --manifest-path service/Cargo.toml   # the gallery itself
cargo run --manifest-path service/Cargo.toml --example serve -- settings.json   # interface and service in a browser
npm --prefix app run vendor                     # after updating three.js, needs npm install
```

| Part | Task |
| --- | --- |
| `app/src` | Interface |
| `app/src-tauri` | The program: shows the interface in a window, hands its requests to the service, puts updates in place, listens to the 3D mouse. No port is opened |
| `explorer/` | What Explorer loads to show the models as icons, only if that is switched on. It never opens a CAD file |
| `service/` | The gallery itself, a library in the program: finds files, keeps the index and the notes, searches, downloads AI models and updates |
| `service/src/safety.rs` | Refuses every write inside a CAD folder, and finds the lock that keeps a file from being deleted |
| `service/src/bin.rs` | Moves a file into the Recycle Bin. One test puts a small file into the real one of Windows, so it runs only by name. Never try a file that is too large for it: Windows takes it, and may then remove for good what is in there |
| `reader/` | `nutfinder-reader`, a program over OpenCASCADE, openNURBS and PDFium: reads all files, the names of the parts inside and stored pictures, draws the thumbnails with the graphics card, and draws PDF pages and DXF drawings. SolidWorks and Inventor files go through the program cadmpeg, BLEND files through the installed Blender. It runs in processes of its own with limits for time and memory |
| `tools/` | `cargo tools`, which builds all of this and the packages |
| `engine/` | `nutfinder-engine`, a program that runs an AI model with ONNX Runtime, on the graphics card or the processor |

`cargo tools package` builds the Windows packages for x64 and ARM64 with all of these, and `cargo tools publish` puts them
into the Releases. `cargo tools reader`, `engine` and `cadmpeg` build the single programs. They leave their results in
`build`, where the app finds the first two during development. cadmpeg must lie in the project folder for that, or
`NUTFINDER_CADMPEG` be its path. The C++ build tools of Visual Studio 2022 are needed. OpenCASCADE takes 10 to 60
minutes, once.

## Versions and updates

The app looks for new versions in the releases of this repository, and checks each package against `SHA256SUMS.txt` there.

To update by hand, close the app and extract the new version into the folder that holds the `Nutfinder` folder, so that it
replaces the files in there. Settings, notes and index are kept.

The index and thumbnails are in the `index` folder next to the app, or in `index_dir` from `config.json`, see
`config.example.json`. AI models are in `%LOCALAPPDATA%\Nutfinder\models`, shared by all copies of the app on a computer, or in
`models_dir` from `config.json`.

## File formats

- Fusion archives are ZIP files with Zstandard compression (method 93). The stored picture is `small.png`, 256 by 256 pixels.
- SLDPRT files store a PNG preview in a raw DEFLATE stream.
- SLDASM files hold only the places of their parts, so the part files must be near.
- SolidCraft designs are ZIP files. `cache/bodies.bin` holds the finished shapes, `cache/thumbnail.png` a picture. Of the 1,080
  files in SolidCraft's own tests 1,012 open as 3D models, 64 have no shape that can be read, and OpenCASCADE does not finish
  with four. A drawing (SCDWG) holds only references to its design.
- Compared with STEP versions of public files, size and volume agree for IGES in 40 of 40, SolidWorks parts in 60 of 60 and
  FreeCAD in 157 of 160 files. The other three differ in content.
- Not supported, because the results could not be trusted: CATIA, NX, Creo and Inventor assemblies.

## Licences

What goes into Nutfinder must allow it to be passed on under the Apache License 2.0. `NOTICE.md` names the larger parts, and
`cargo tools package` writes the licences of everything in a package into its `THIRD_PARTY_NOTICES.txt`.
