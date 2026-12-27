# Terrain textures

The default ground textures a new terrain is painted with. Each folder holds a
2048 px colour map (`albedo.jpg`), a 2048 px OpenGL-convention normal map
(`normal.jpg`), a 1024 px packed ambient occlusion / roughness / metallic map
(`arm.jpg`, R = AO, G = roughness, B = metallic) and a 1024 px greyscale height
map (`height.jpg`, white is high).

They are from [ambientCG](https://ambientcg.com) and
[Poly Haven](https://polyhaven.com), and all are **CC0** (public domain): no
attribution is required, and they may be used, changed and shipped in anything.

| Folder | Source |
|---|---|
| `grass` | ambientCG [Grass004](https://ambientcg.com/a/Grass004) |
| `dirt` | Poly Haven [rocky_trail](https://polyhaven.com/a/rocky_trail) |
| `rock` | Poly Haven [marble_cliff_05](https://polyhaven.com/a/marble_cliff_05), a cliff 20 m across |
| `snow` | ambientCG [Snow006](https://ambientcg.com/a/Snow006) |

They were chosen for how little their repeat shows: even brightness across the
whole image, and no single feature (a footprint, a large stone, a brown patch)
that the eye picks out again in the next tile. Hold a replacement to the same
test, tiled four by four.

They were downloaded at 2k and re-saved as JPEG at quality 88 (colour, ARM)
and 90 (normals, height) to keep the editor small. The snow colour map was
brightened, since the photo is exposed grey, and the grass and snow roughness
was raised, since both scans read as wet. ambientCG's separate occlusion and
roughness maps were packed into `arm.jpg`.

After changing any of them, move the version in
`renzora_shader::material::landscape_preset::default_texture_path`, so projects
keep the pictures their materials were tinted for, and measure the height
statistics in `alpine_spec` again.
