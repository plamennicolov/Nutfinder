<div align="center">

<img src="app/app-icon.png" width="112" alt="">

# Nutfinder

**Find the part, not the file name.**

A fast, private gallery for your CAD files on Windows, with thumbnails, a 3D viewer and a search that understands
what you describe.

</div>

![The gallery: thumbnails of 3D parts, with folders and file types on the left](docs/gallery.webp)

You modelled that bracket two years ago. It is in one of forty folders, and it is called `final_v3_new.step`. Nutfinder
shows every model you have as a picture, opens it in a moment, and finds it when you type *bracket under 100 mm*.

It needs no CAD program, no account and no cloud, and it never changes the content of your files.

## What it does

**See everything.** Thumbnails of all your models, in four styles, sorted by date, name or size. Parts turn under the
pointer.

**Find it by describing it.** Type part of a name, or what the part is. Add conditions in plain words: *pulley under
200 mm*, *step files from this year*, *more than 20 parts*. Or start from one file and find those that look like it.

![A search for a bracket under 100 mm, with the bracket first](docs/search.webp)

**Look closer.** Real STEP edges instead of triangles, wireframes with or without hidden edges, a filled section cut,
standard views, perspective or parallel, free orbit or a turntable, a part that turns by itself, and support for 3D
mice.

**Remember what it was for.** Add version, purpose, tags and notes to any file. The search finds them too, and they are
kept apart from your CAD files.

**Take it to another program.** Save SolidWorks, Inventor, Fusion, SolidCraft, FreeCAD, IGES and BREP files as STEP, which every
CAD program opens. Nutfinder reads the new file again, compares it with what it read from the original, and tells you if
they differ or a part could not be read. The converter is new and still being tested, so measure important parts before you
make them.

**Work from Explorer.** If you like, a double click opens a CAD file in a small Nutfinder window, and Explorer shows the
model itself as its icon. To edit a file, open it from Nutfinder in the program you chose for its type.

![A ball bearing cut open in the 3D viewer, with its size, volume and similar files beside it](docs/viewer.webp)

## Files it opens

| | |
| --- | --- |
| **Exact models** | STEP, IGES, BREP |
| **Meshes** | STL, 3MF, OBJ, PLY |
| **CAD programs** | SolidWorks parts and assemblies, Fusion (F3D, F3Z), SolidCraft, Inventor parts and assemblies, Rhino (3DM), FreeCAD |
| **Drawings** | DXF, PDF |
| **3D scans** | Projects of Revo Metro and Revo Scan 6 |
| **Blender** | BLEND, if Blender is installed |

None of the other programs has to be installed. SolidWorks drawings and blocks show the preview picture stored in them.

## Private by design

- **Your CAD files are never changed.** Nutfinder writes nothing into your CAD folders, except a STEP file if you save
  one there, and that never replaces another file. It deletes a file only when you
  choose Delete and confirm it, and only into the Recycle Bin. A lock in the settings prevents that for a whole folder.
- **The search runs on your PC.** Your files, pictures and searches are not sent anywhere.
- **It goes online only for** updates, an AI model if you choose one, and files that are only in OneDrive, when you open
  them. WebView2, the part of Windows that shows the interface, may contact Microsoft on its own.

## The search, with or without AI

The search works without AI: it knows synonyms, forgives typing mistakes, reads the names of the parts inside a file and
compares shapes. You can add an AI model that also looks at the pictures. It is a single download of about 1 GB, runs on
your graphics card or processor, and can be removed at any time. Nutfinder tells you beforehand whether a model suits your
PC.

## Install

You need a 64-bit PC with Windows 11, or with Windows 10 and Microsoft's WebView2, which most of them have. A graphics card
is not necessary. The version for ARM64 PCs, those with a Snapdragon processor, is coming in mid-January 2027, because the
means to test it are limited until then.

1. Download the zip from the [releases page](https://github.com/plamennicolov/Nutfinder/releases).
2. Extract it to a folder of your own, not to Program Files.
3. Start **Nutfinder.exe**, choose how to search, and add a folder with CAD files.

Windows may warn you at the first start, because the program is not signed. *More info* and then *Run anyway* start it. The
releases page has the SHA-256 of each package, so you can check your download.

There is no installer. Settings, notes and the index stay in the program's folder. New versions install themselves if you
allow it in the settings.

If something looks wrong or a file does not open, please
[report it](https://github.com/plamennicolov/Nutfinder/issues).

**Nutfinder is free.** If it saves you time, you can buy me a coffee:

[![Buy me a coffee](docs/coffee.svg)](https://buymeacoffee.com/plamennicolov)

## Build it yourself

Nutfinder is written in Rust, with an interface in plain JavaScript. [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) describes
the parts, the tests and how to build the packages.

## Licence

Nutfinder is open source under the [Apache License 2.0](LICENSE). You may use it, change it and build your own work on it,
also commercially. If you pass on Nutfinder or something made from it, you must keep the credit and the link to this
project from the file [NOTICE](NOTICE), include the licence, and say what you changed.

Nutfinder stands on the work of others, among them Open CASCADE Technology, cadmpeg, ezf3d, openNURBS, PDFium, ONNX Runtime
and three.js. [NOTICE.md](NOTICE.md) names them and their licences. The AI models are not
part of Nutfinder and have licences of their own.

The names of other programs and formats belong to their owners. Nutfinder is not connected with any of them.
