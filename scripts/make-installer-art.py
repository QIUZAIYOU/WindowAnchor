"""Build the NSIS-only brand bitmaps from the Calm Instrument design tokens.

The installer ships these as compiled assets; its text and controls stay native.
Run from the repository root: python scripts/make-installer-art.py
"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "src-tauri" / "icons" / "installer"
ICON = Image.open(ROOT / "assets" / "app-icon.png").convert("RGBA")
FONT_DIR = Path("C:/Windows/Fonts")
S = 4  # supersampled before the final 24-bit BMP


def font(name, size):
    return ImageFont.truetype(str(FONT_DIR / name), round(size * S))


def rgb(hex_color):
    return tuple(int(hex_color[i:i + 2], 16) for i in (0, 2, 4))


def icon(canvas, x, y, size):
    mark = ICON.resize((size * S, size * S), Image.LANCZOS)
    canvas.paste(mark, (x * S, y * S), mark)


def sidebar():
    w, h = 164, 314
    img = Image.new("RGB", (w * S, h * S), rgb("102B24"))
    d = ImageDraw.Draw(img)
    for y in range(6, h, 16):
        for x in range(5, w, 16):
            r = 0.7 * S
            d.ellipse((x * S - r, y * S - r, x * S + r, y * S + r), fill=rgb("25483D"))
    d.ellipse((102 * S, 146 * S, 284 * S, 328 * S), outline=rgb("21483C"), width=S)
    icon(img, 17, 25, 34)
    d.text((57 * S, 29 * S), "WindowAnchor", font=font("seguisb.ttf", 13), fill=rgb("FAFDFB"))
    d.text((58 * S, 46 * S), "窗 口 归 位", font=font("msyh.ttc", 8), fill=rgb("9EBAAF"))
    d.text((18 * S, 116 * S), "让常用的窗口，", font=font("msyhbd.ttc", 17), fill=rgb("F4F9F6"))
    d.text((18 * S, 144 * S), "回到熟悉的位置。", font=font("msyhbd.ttc", 17), fill=rgb("D2F36B"))
    # Quiet layered-window illustration, the same motif as the design rail.
    d.rounded_rectangle((12*S, 211*S, 122*S, 275*S), radius=8*S, fill=rgb("153A30"), outline=rgb("315448"), width=S)
    d.rounded_rectangle((27*S, 225*S, 145*S, 293*S), radius=8*S, fill=rgb("112E26"), outline=rgb("5D865D"), width=S)
    for n in range(3):
        r = 1.6 * S; cx = (40 + n * 6) * S; cy = 239 * S
        d.ellipse((cx-r, cy-r, cx+r, cy+r), fill=rgb("D2F36B") if n == 0 else rgb("608278"))
    d.rounded_rectangle((34*S, 245*S, 61*S, 264*S), radius=4*S, fill=rgb("A9CDBF"), outline=rgb("E1EDE5"), width=S)
    d.rounded_rectangle((46*S, 252*S, 110*S, 284*S), radius=4*S, fill=rgb("D2F36B"), outline=rgb("EEFAD0"), width=S)
    d.rounded_rectangle((52*S, 258*S, 62*S, 268*S), radius=2*S, fill=rgb("173D33"))
    d.rounded_rectangle((85*S, 272*S, 103*S, 275*S), radius=1*S, fill=rgb("6A8E4B"))
    d.ellipse((102*S, 245*S, 114*S, 257*S), fill=rgb("102B24"), outline=rgb("D2F36B"), width=S)
    d.ellipse((106*S, 249*S, 110*S, 253*S), fill=rgb("D2F36B"))
    d.line((18*S, 303*S, 146*S, 303*S), fill=rgb("2B5043"), width=S)
    return img.resize((w, h), Image.LANCZOS)


def header():
    w, h = 150, 57
    img = Image.new("RGB", (w * S, h * S), rgb("EDF1ED"))
    d = ImageDraw.Draw(img)
    # Matches MUI_BGCOLOR so the bitmap blends into the native header.
    # Icon-only mark: the native header supplies the title, so no duplicated wordmark.
    icon(img, 112, 13, 28)
    return img.resize((w, h), Image.LANCZOS)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for name, img in (("sidebar.bmp", sidebar()), ("header.bmp", header())):
        path = OUT / name
        img.save(path, "BMP", dpi=(96, 96))
        print(f"{path.relative_to(ROOT)}  {img.width}x{img.height}  {img.mode}  {path.stat().st_size} bytes  {img.info.get(chr(100)+chr(112)+chr(105))}")


if __name__ == "__main__":
    main()
