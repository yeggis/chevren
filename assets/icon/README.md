# App icon assets

Generated once from `chevren-1024.png` / `chevren.svg` (Figma "simge/Ç1"); nothing is converted at build time.
The 16 and 24 px sizes are separate simplified drawings (spec 12.1), copied as is.

```sh
for n in 32 48 64 128 256 512; do magick chevren-1024.png -filter Lanczos -resize ${n}x$n hicolor/${n}x$n/apps/chevren.png; done
python3 - <<'PY'  # magick has no ICO coder here: pack the PNGs (16,24,32,48,64,256) into an ICO with PNG entries
import struct
sizes=[16,24,32,48,64,256]
imgs=[open(f'hicolor/{n}x{n}/apps/chevren.png','rb').read() for n in sizes]
out=struct.pack('<HHH',0,1,len(sizes)); off=6+16*len(sizes); body=b''
for n,d in zip(sizes,imgs):
    out+=struct.pack('<BBBBHHII',n%256,n%256,0,0,1,32,len(d),off+len(body)); body+=d
open('chevren.ico','wb').write(out+body)
PY
```
