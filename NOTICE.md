# Work of others in Nutfinder

The credit for Nutfinder itself is in the file `NOTICE`.

The package contains `cadmpeg.exe`, built from the unchanged source of cadmpeg 0.7.18 with only some of its formats, see
`tools/src/cadmpeg.rs`: https://github.com/cadmpeg/cadmpeg, Apache License 2.0. The licence and those of the
libraries in it are in `THIRD_PARTY_NOTICES.txt` in the package.

The folder `reader` in the package contains libraries of Open CASCADE Technology 8.0.1 (the `TK*.dll` files), built from its
unchanged source with only the parts the app needs, see `tools/src/reader.rs`: https://github.com/Open-Cascade-SAS/OCCT,
Copyright (c) OPEN CASCADE SAS, GNU Lesser General Public License 2.1 with the Open CASCADE exception. They are separate
files, so anyone may replace them with their own build. The licence, the exception and the address of the source are in
`THIRD_PARTY_NOTICES.txt` in the package.

`nutfinder-reader.exe` contains openNURBS, https://github.com/mcneel/opennurbs, Copyright (c) Robert McNeel & Associates. Its
licence is in `THIRD_PARTY_NOTICES.txt` in the package.

It also contains the unchanged acadrust, which reads DXF drawings, Mozilla Public License 2.0. Its source is at
https://crates.io/crates/acadrust and https://github.com/hakanaktt/acadrust, in the version that `reader/Cargo.lock` names.

`reader/pdfium.dll` is PDFium, https://pdfium.googlesource.com/pdfium, from the package pypdfium2, see `tools/src/sources.rs`.
Its licence and those of the libraries in it are in `THIRD_PARTY_NOTICES.txt` in the package.

The folder `engine` contains ONNX Runtime and its part for graphics cards, https://github.com/microsoft/onnxruntime,
Copyright (c) Microsoft Corporation, MIT License, and the DirectX Shader Compiler (`dxcompiler.dll`),
https://github.com/microsoft/DirectXShaderCompiler, under the licences of LLVM and Microsoft. The texts are in
`THIRD_PARTY_NOTICES.txt` in the package. Microsoft's file may be used only on Windows.

`reader/src/asm.rs`, `solids.rs` and `fusion.rs` build on what the ezf3d project found out about the Fusion
file format, and contain code adapted from it: https://github.com/AlexSabaka/ezf3d

MIT License

Copyright (c) 2026 ezf3d contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

`reader/src/solidcraft` reads the files of SolidCraft from the description of its format, and contains none of its code:
https://github.com/tangency-labs/solidcraft, MIT License or Apache License 2.0. SolidCraft is a name of Tangency Labs.

The interface contains three.js (`app/src/vendor/three.js`), which draws the 3D view: https://github.com/mrdoob/three.js

MIT License

Copyright © 2010-2026 three.js authors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
