"""Run after cargo build with Python 3 and PyMuPDF installed."""
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen

import pymupdf as pdf

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target/debug/nightly-journal-server"
LINE = "Before  東京 🌙 after.  Café déjà vu."
PROMPT = "今日  は？ 🌙"
LONG = "あ" * 105
TRANSCRIPT = LINE + "\n\n  indented  text\n" + LONG + "\n" + "\n".join([LINE] * 90)


def verify(base):
    def save(text):
        entry = dict(title="Evening", summary=LINE, mood="neutral", tags=["one", "two", "three"],
                     raw_transcript=text, prompt=PROMPT, action_items=[], audio_duration_seconds=30)
        req = Request(base + "/entries", json.dumps(entry).encode(), {"Content-Type": "application/json"})
        return base + "/entries/" + json.load(urlopen(req))["id"]

    url = save(TRANSCRIPT)
    plain = urlopen(url + "/export?format=text").read().decode()
    assert plain.endswith("Transcript\n" + TRANSCRIPT + "\n")
    doc = pdf.open(stream=urlopen(url + "/export?format=pdf").read(), filetype="pdf")
    assert len(doc) >= 3
    lines = [line for page in doc for block in page.get_text("dict")["blocks"]
             for line in block["lines"]]
    text = ["".join(s["text"] for s in line["spans"]) for line in lines]
    assert text[text.index("Prompt") + 1] == PROMPT
    start = text.index("Transcript") + 1
    assert text[start:start + 2] == [LINE, "  indented  text"]
    assert lines[start + 1]["spans"][0]["origin"][1] - lines[start]["spans"][0]["origin"][1] == 30
    assert "".join(text[start + 2:-90]) == LONG
    assert text[-90:] == [LINE] * 90
    # Render the original glyphs independently from the full fonts. Compare the
    # pixels at the same baseline, excluding any ink from neighboring letters.
    reference = pdf.open()
    page = reference.new_page(width=612, height=792)
    writer = pdf.TextWriter(page.rect)
    fonts = [pdf.Font(fontfile=str(ROOT / "fonts" / name))
             for name in ("notosansjp.ttf", "notoemoji.ttf")]
    chars = [char for block in doc[0].get_text("rawdict")["blocks"] for line in block["lines"]
             for span in line["spans"] for char in span["chars"]]
    boxes = []
    for symbol in "東京🌙é":
        char = next(c for c in chars if c["c"] == symbol)
        writer.append(char["origin"], symbol, font=fonts[int(symbol == "🌙")], fontsize=11)
        box = pdf.Rect(char["bbox"])
        box.x0 += 0.5
        box.x1 -= 0.5
        boxes.append(box)
    writer.write_text(page)
    for box in boxes:
        def raster(source):
            return source.get_pixmap(matrix=pdf.Matrix(4, 4), clip=box, colorspace=pdf.csGRAY).samples
        expected, actual = raster(page), raster(doc[0])
        assert min(expected) < 100
        assert sum(abs(a - b) for a, b in zip(actual, expected)) / len(expected) < 5
    assert json.load(urlopen(url))["raw_transcript"] == TRANSCRIPT
    try:
        urlopen(save("Unsupported \U0010ffff") + "/export?format=pdf")
        raise AssertionError("Unsupported output was silently substituted")
    except HTTPError as error:
        assert error.code == 422 and "U+10FFFF" in json.load(error)["detail"]


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder, socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        sock.close()
        base = f"http://127.0.0.1:{port}"
        env = dict(os.environ, JOURNALS_DIR=folder, BACKEND_HOST="127.0.0.1", BACKEND_PORT=str(port),
                   TLS_ENABLED="false", MDNS_ENABLED="false", TRAY_ENABLED="false")
        proc = subprocess.Popen([str(BINARY)], env=env, stdout=subprocess.DEVNULL)
        try:
            for attempt in range(100):
                try:
                    urlopen(base + "/health").close()
                    break
                except URLError:
                    time.sleep(0.1)
            verify(base)
        finally:
            proc.terminate()
            proc.wait()
