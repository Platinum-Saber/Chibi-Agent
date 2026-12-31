# Add a 3D model

Raphael ships with five 3D characters. Tray → **Outfit** picks one:

| Outfit | Character | By | Licence |
|---|---|---|---|
| `vita` | Vita | VRoid Project (pixiv) | CC0 1.0 |
| `victoria` | Victoria Rubin | VRoid Project (pixiv) | CC0 1.0 |
| `shibu` | Darkness Shibu | VRoid Project (pixiv) | CC0 1.0 |
| `kit` | Kit | [Almighty](https://almighty.you), made with AI | free to use, change and pass on; credit Almighty; no sexual or violent content |
| `singer` | Singer | [Almighty](https://almighty.you), made with AI | same as Kit |

Sources and checksums: `packaging/characters.json`.

You can also add your own. The models used during development can't be redistributed, so these two names are free for yours:
- `raphael.vrm` becomes her **serious form**: she transforms from the chibi into it for work, alerts and "serious mode", and it's the **Raphael** outfit;
- `rimuru.vrm` is the **Rimuru** outfit.

## 1. Get a VRM
Any humanoid VRM (0.x or 1.0) works, for example one made in VRoid Studio. **Check its licence**: use it only as its terms allow, and don't redistribute a model whose licence forbids it.

## 2. Put it in place
Copy the file into the app's `overlay3d\models\` folder with one of these names:

```
%LOCALAPPDATA%\Programs\Raphael\overlay3d\models\raphael.vrm
%LOCALAPPDATA%\Programs\Raphael\overlay3d\models\rimuru.vrm
```

Restart Raphael (tray → Restart agent). The first start with a new model takes up to 30 s while Godot imports it. Uninstalling keeps this folder.

## 3. Use it
- Tray → **Switch to 3D model** (or Customize → Look) wears it full-time; **Switch to 2D art** goes back.
- Tray → **Outfit** picks any 3D character whose file is there.
- In the chibi outfit she turns into the 3D Raphael when she works; say "chibi mode" / "serious mode" to stay in one form.
- Middle-drag turns her; Customize → Look sets her height and walking pace.

## Motions (optional)
Without extra files she uses simple built-in motions. Better ones come from [Mixamo](https://www.mixamo.com) (free with an Adobe account; Adobe allows them in your projects, not redistribution as raw files, so none ship):
1. Download each take as **FBX, Without Skin, 30 fps** ("In Place" for walks).
2. Copy them to `overlay3d\anims\mixamo\`.
3. `overlay3d\clip_sources.cfg` lists which takes play each slot (idle, talk, think, dances, landings…); the file names there are the ones it looks for. Details: `overlay3d\README.md` → Her clips and expressions.

## Troubleshooting
`%LOCALAPPDATA%\ChibiAgent\logs\godot3d.log` is the renderer's log, and `overlay.log` says when an outfit is skipped ("model not found") or when the renderer couldn't start (she then goes back to the 2D body).
