from pathlib import Path

from PIL import Image, ImageDraw


ROOT = Path(__file__).resolve().parent
NAVY = "#102638"
MINT = "#64E1C7"
ICE = "#F1FFFC"
LANCZOS = Image.Resampling.LANCZOS


def mark(size, tray=False):
    scale = 6
    factor = size * scale / 100
    image = Image.new("RGBA", (size * scale, size * scale))
    draw = ImageDraw.Draw(image)

    def box(points):
        return tuple(round(value * factor) for value in points)

    def line(points, color, width):
        points = [box(point) for point in points]
        draw.line(points, color, width=round(width * factor), joint="curve")
        radius = width * factor / 2
        for x, y in (points[0], points[-1]):
            draw.ellipse((x - radius, y - radius, x + radius, y + radius), fill=color)

    inset = 3 if tray else 5
    draw.rounded_rectangle(box((inset, inset, 100 - inset, 100 - inset)), round(25 * factor), fill=NAVY)
    if not tray:
        draw.rounded_rectangle(box((7, 7, 93, 93)), round(22 * factor), outline="#276058", width=max(1, round(factor)))
    line(((25, 43), (25, 34), (31, 28), (62, 28), (71, 37)), ICE, 10 if tray else 8)
    line(((71, 37), (62, 46)), ICE, 10 if tray else 8)
    line(((75, 57), (75, 66), (69, 72), (38, 72), (29, 63)), MINT, 10 if tray else 8)
    line(((29, 63), (38, 54)), MINT, 10 if tray else 8)
    return image.resize((size, size), LANCZOS)


def wizard_art():
    width, height = 164, 314
    image = Image.new("RGB", (width, height))
    draw = ImageDraw.Draw(image)
    for y in range(height):
        weight = y / height
        draw.line((0, y, width, y), fill=(int(16 - 3 * weight), int(38 + 14 * weight), int(56 + 6 * weight)))
    for offset in (0, 17, 34):
        draw.rounded_rectangle((-43 + offset, 165 + offset, 162 + offset, 348 + offset), 37, outline="#215850", width=2)
    draw.rounded_rectangle((31, 47, 133, 149), 28, fill="#194451")
    icon = mark(96)
    image.paste(icon, (34, 50), icon)
    image.save(ROOT / "wizard.bmp")

    header = Image.new("RGB", (150, 57), "#FFFFFF")
    draw = ImageDraw.Draw(header)
    draw.rounded_rectangle((94, -12, 173, 69), 24, fill="#E1F8F1")
    icon = mark(38)
    header.paste(icon, (103, 9), icon)
    header.save(ROOT / "header.bmp")


if __name__ == "__main__":
    mark(512).save(ROOT / "logo.png", optimize=True)
    mark(256).save(ROOT / "clipbridge.ico", sizes=[(n, n) for n in (16, 20, 24, 32, 48, 64, 128, 256)])
    mark(48, tray=True).save(ROOT / "tray.ico", sizes=[(n, n) for n in (16, 20, 24, 32, 48)])
    wizard_art()
