# Goke GK7205V200 SDK headers

Userspace MPI headers (`gk_api_*.h`, `comm_*.h`, `common.h`, …) for the Goke
V4 family: gk7205v200, gk7205v300, gk7202v300, gk7605v100. `autoconf.h` is
configured for `CONFIG_GK7205V200` with the `arm-gcc6.3-linux-uclibceabi`
toolchain. They match the `GK_API_*` symbols exported by `libgk_api.so` from
OpenIPC firmware.

## Source

- Repository: https://github.com/OpenIPC/openhisilicon
- Path: `include/`
- Commit: `6b325b8a4f0c91b768123eede3e0b43e02f0d7df` (2026-12-01)

Copied unmodified.

## Libraries

`lib/` holds the prebuilt vendor libraries goke-sys links against, taken
from OpenIPC firmware `2.5.11.22` (master+c734841, 2025-11-22) and identical
to `/usr/lib` on a camera running it. The same files are in the OpenIPC
firmware repository under `general/package/goke-osdrv-gk7205v200/files/lib`
(those still carry a `.comment` section the firmware build strips).

They are built against uClibc and run on OpenIPC's musl, see
`../../src/uclibc_compat.c` for what that takes.

## License

The openhisilicon repository is distributed under GPL-3.0, see `LICENSE` in
this directory. The headers themselves carry a Goke copyright notice.

## Updating

```sh
git clone --depth 1 https://github.com/OpenIPC/openhisilicon.git /tmp/openhisilicon
rm -r include && cp -r /tmp/openhisilicon/include include
git -C /tmp/openhisilicon log -1 --format='%H %cs'   # update the commit above
```
