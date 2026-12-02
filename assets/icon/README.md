# App icon assets

Sources: `chevren.svg` (32 px and larger), `chevren-16.svg` and `chevren-24.svg` (separate simplified drawings, spec 12.1).
All are Figma exports; the export adds a canvas `<rect ... fill="#E5E5E5"/>` as line 2, which must be deleted before
rasterizing so the corners stay transparent. Nothing is converted at build time.

```sh
for n in 32 48 64 128 256 512; do rsvg-convert -w $n -h $n chevren.svg -o hicolor/${n}x$n/apps/chevren.png; done
rsvg-convert -w 1024 -h 1024 chevren.svg -o chevren-1024.png
for n in 16 24; do rsvg-convert -w $n -h $n chevren-$n.svg -o hicolor/${n}x$n/apps/chevren.png; done
python3 - <<'PY'  # one-off: pack the PNGs (16,24,32,48,64,256) into an ICO with PNG entries
import struct
sizes=[16,24,32,48,64,256]
imgs=[open(f'hicolor/{n}x{n}/apps/chevren.png','rb').read() for n in sizes]
out=struct.pack('<HHH',0,1,len(sizes)); off=6+16*len(sizes); body=b''
for n,d in zip(sizes,imgs):
    out+=struct.pack('<BBBBHHII',n%256,n%256,0,0,1,32,len(d),off+len(body)); body+=d
open('chevren.ico','wb').write(out+body)
PY
```
