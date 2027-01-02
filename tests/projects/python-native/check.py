from io import BytesIO

from PIL import Image

example = Image.new("RGB", (4, 3), (10, 20, 30))
png = BytesIO()
example.save(png, "PNG")
png.seek(0)
with Image.open(png) as decoded:
    assert decoded.size == (4, 3)
    assert decoded.getpixel((1, 1)) == (10, 20, 30)
