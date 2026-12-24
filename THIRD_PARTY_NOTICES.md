# Third-Party Notices

Device HUB bundles or derives from the following third-party works.

## Vendored code

| Package | Copyright | License | Notes |
| --- | --- | --- | --- |
| `vendor/gpui-pre`, `vendor/gpui-pre-windows` | Zed Industries | Apache-2.0 (`LICENSE-APACHE` in each source dir; `licenses/gpui-pre*-LICENSE-APACHE` in Windows packages) | GPUI fork with a GPU backdrop-filter patch; see `vendor/README.md` in the source tree |
| Shader material adapted from gpui-liquid-glass | 1234igor | MIT (`licenses/gpui-liquid-glass-LICENSE-MIT`) | DirectX adaptation of revision `c002c4d3758f934fdfaf173e8214a24eb65a05cd` |

## Bundled fonts (`crates/device-hub/fonts/`)

All embedded into `device-hub.exe` at build time.

| Font | Copyright | License |
| --- | --- | --- |
| Geist | The Geist Project Authors | SIL OFL 1.1 (`licenses/Geist-OFL.txt`) |
| IBM Plex Sans JP | IBM Corp. | SIL OFL 1.1 (`licenses/IBMPlexSansJP-OFL.txt`) |
| Zen Maru Gothic | The Zen Maru Gothic Authors | SIL OFL 1.1 (`licenses/ZenMaruGothic-OFL.txt`) |

## Icons

The UI includes SVG paths derived from [Lucide](https://lucide.dev) (ISC,
with MIT terms for icons derived from Feather). See `licenses/lucide-LICENSE`.

## Analysis material

The repository documents observed protocol behavior and includes device
report captures used as test fixtures. Copies of vendor web bundles and
extracted source files are kept outside the tracked source tree.

## Optional Razer Tartarus V2 integration

The Windows driver loads the user's existing Razer mapping engine (Razer USA Ltd.)
at runtime. This project does not bundle Razer binaries, profiles, logs or drivers.
The HID and mapping descriptions document observations on a connected device and
the installed DLL's interface. Public references for the key layout, scan codes and
HID report fields include the [Razer Tartarus V2 guide](https://dl.razerzone.com/master-guides/RazerSynapse3/TartarusV2-00000555-en.pdf#page=9),
[Microsoft keyboard input documentation](https://learn.microsoft.com/en-us/windows/win32/inputdev/about-keyboard-input)
and the [OpenRazer report definitions](https://github.com/openrazer/openrazer/blob/master/driver/razerchromacommon.c).
