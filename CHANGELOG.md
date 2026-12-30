# Changelog

## [Unreleased]

## [1.1.1]

- The window of a single file has "Open in" with the program for that file type on top, in colour, and "Open in Nutfinder" below it.
- Fixed: a part that is zoomed in stays inside the rounded frame of the 3D view, in the gallery and in the window of a single file.

## [1.1.0]

A new milestone: Nutfinder is now also a format converter. It saves parametric CAD models as STEP, which every CAD program opens, and it needs none of the programs that made them.

### Formats that become STEP

- SolidWorks parts and assemblies (SLDPRT, SLDASM)
- Inventor parts and assemblies (IPT, IAM)
- Fusion (F3D, F3Z)
- SolidCraft (SC, SCPRT, SCASM)
- FreeCAD (FCStd)
- IGES (IGS, IGES) and BREP (BREP, BRP)

### How it works

- Choose "Convert to STEP…" in the menu of a file or beside its 3D view, and then where the new file goes. It never replaces another file, and the original is only read.
- The new file has the exact solids and surfaces, with their names, places and colours. What is hidden in the original is left out.

### It checks its own work

- Nutfinder reads every new STEP file again and compares its size, volume and number of bodies with what it read from the original.
- It warns you if they differ, if faces or parts are missing, if a solid is not quite closed, or if an assembly has cuts of its own that could not be read. A file that cannot be read again is not saved.

### Testing is ongoing

- The converter is new, and we are still testing it with more files. The check cannot tell whether Nutfinder read a closed format such as SolidWorks, Inventor or Fusion rightly in the first place. So measure important parts before you make them.
- A STEP file cannot hold sketches, the steps of the design, or bodies made of triangles. In Fusion files such bodies are left out without a warning.
- Inventor files of 2024 and later are not tested yet, and assemblies with model states may not open.

### Also new

- Inventor assemblies open in 3D, with their parts from the same folder, the folders below it, or the place where the assembly expects them. Nutfinder says so if parts are missing.
- SolidWorks assemblies find their parts in more places too.

## [1.0.0]

The first public version. New since 0.16.0, the last one that was tested privately:

- A small button beside the view cube, or the key R, turns the model steadily until you press it again. The slider next to it sets the speed, from 5 to 60 seconds for a whole turn. The model waits while you hold it, goes on turning in the next file, and long parts stay in sight all the way round.
- Models can turn as on a turntable, where they stay upright and never go upside down, also with a 3D mouse. Free orbit stays the default; the choice is in the settings of the 3D view.
- The settings of the 3D view have a page of their own, so "Appearance" is shorter. The sliders for shadows and outline are only there while their switch is on.
- "Detail", a second slider for the light outline in dark mode, sets how small an opening still gets a line: from mostly the outer contour to every gap. It is below the thickness in the settings, and an open model shows the change at once.
