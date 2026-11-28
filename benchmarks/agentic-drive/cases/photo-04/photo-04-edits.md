# photo-04 edit recipe

**Source** `photo-04-source.jpg`  
**Reference output** `photo-04-out.jpg`

Start with `photo-04-source.jpg`. The target is a high-contrast, backlit composition. The bridge underside and bottom crossbeam read as near-black silhouettes, the sky through the bridge is pale cyan, and direct light on the tiled facade and glass is warm.

## Crop and alignment

- Crop the 2740 × 1830 source to **2436 × 1827 px (4:3)**. Use the source box **(1, 1, 2437, 1828)** with right and bottom bounds exclusive. Remove 1 px from the left, 303 px from the right, 1 px from the top, and 2 px from the bottom.
- Keep the pixel scale, camera tilt, converging lines, and lens geometry. Matching patches across the two images consistently puts the source 1 px right and 1 px down from the corresponding target patch. The partial wall lettering at far right disappears in the crop.

## Global tone

- Make a steep S-curve with a lifted upper midrange and a short shoulder to white. A practical starting approximation for a luma curve on a perceptual 8-bit scale is `0→0, 18→0, 25→2, 35→6, 45→14, 55→27, 65→41, 75→54, 90→77, 105→98, 120→120, 135→141, 150→160, 165→178, 180→198, 195→214, 210→225, 225→238, 240→252, 250→255, 255→255`. Treat these observed tone relationships as starting points. Color changes also affect measured luma.
- Let the deepest underpass, left diagonal underside, and most of the bottom crossbeam go fully black. If needed, use broad feathered masks within those shapes to reach black without erasing rail edges or the band of illuminated wall texture on the right.
- Keep the sun and some bright cloud cores close to white, with shape still visible in the softer cloud margins. In the target roughly 47% of the frame measures at or below grayscale 3/255 and roughly 4.6% measures at or above 253/255 on a standard RGB-weighted grayscale conversion.

## Color and detail

- Shift the blue sky toward turquoise. In HSL, move the blue range toward aqua, with a modest saturation boost. In a sky or blue-range mask, aim for about **189, 231, 234** in the upper blue patch from **200, 211, 226** in the source. If using channel curves in the mask, the net changes there are roughly −11 R, +20 G, +8 B from the source. Fade the adjustment toward white cloud cores. Let the cyan carry into the cool glass and reflected strips where visible.
- Warm the sunlit tiles and the immediate sun glint toward peach. A warm-color mask or a warm highlight grade restricted to this area should give the illuminated tiles roughly +15 to +20 red relative to the source, with green and blue close to their original levels. Use a luminosity gate or feather into the shade so the wall grid and shaded tile sections stay darker and subdued. Keep the existing glare and warm fringes on the glass supports.
- Suppress the yellow-green cast in the right-hand rough wall, especially in its shadow. Reduce yellow/green saturation there and let the contrast curve deepen its shade. In the brighter textured band preserve a slightly warm gray. A useful visual distinction is the cool sky, peach tile glow and near-neutral wall shade.
- Preserve visible grain and the hard geometry of the rails, tile grid and wall. A light texture or clarity pass can support the grain on the illuminated rough wall and the dark tile grout. Start around +5 to +15 if needed after the curve, then back off if bright edges develop halos. The aligned detail comparison shows no clear isolated retouching that warrants a healing pass.

## Validate

Use these rounded 8-bit RGB means from roughly 60 × 60 px patches as checks. Coordinates are on the cropped canvas from its upper-left corner. Export a high-quality JPEG at 2436 × 1827 px and confirm the bridge ribs and tile grid align at 100%.

| Cropped patch center | Source RGB | Target RGB |
|---|---|---|
| Upper blue sky (1490, 43) | 200, 211, 226 | 189, 231, 234 |
| Pale cloud (1110, 158) | 237, 237, 241 | 245, 249, 252 |
| Sunlit tile edge (1480, 490) | 152, 138, 114 | 169, 138, 112 |
| Midtone tile (1745, 640) | 140, 125, 94 | 154, 124, 92 |
| Shaded tile (1870, 1070) | 94, 90, 65 | 77, 74, 61 |
| Lit right wall (2200, 220) | 104, 96, 65 | 93, 86, 73 |
| Shaded right wall (2240, 580) | 47, 48, 32 | 19, 19, 18 |
| Black bridge underside (450, 1100) | 12, 11, 7 | 0, 0, 0 |
| Black lower beam (1600, 1560) | 16, 17, 12 | 0, 0, 0 |
