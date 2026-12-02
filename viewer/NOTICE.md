# Quanta Viewer notices

The browser renderer incorporates rawler 0.8.0 under the GNU Lesser General Public License version 2.1. It includes Quanta's single-thread WebAssembly port of rawler's Markesteijn X-Trans demosaicer, based on rawler commit `ae01bcb2d0f8a74f9dfbb9f7b5c7e315c8e668b7`. The port removes the native timing and parallel execution calls. Its source retains the upstream credits and license identifier.

The LGPL license accompanies this Viewer. The corresponding source archive on the same [Quanta release](https://github.com/cyruscook/quanta/releases) contains the Viewer source, WebAssembly build script, Cargo lockfile, vendored dependency sources, and license texts. Recipients may modify Quanta for their own use and reverse engineer it to debug modifications to the LGPL library.
