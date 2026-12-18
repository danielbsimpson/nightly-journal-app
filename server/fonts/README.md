The fonts are static regular-weight instances of Google Fonts' Noto Sans JP
and monochrome Noto Emoji, distributed under the accompanying OFL licenses.
Sources and reproduction with fontTools 4.69.1

    https://github.com/google/fonts/tree/main/ofl/notosansjp
    https://github.com/google/fonts/tree/main/ofl/notoemoji

    python -m fontTools.varLib.instancer "NotoSansJP[wght].ttf" wght=400 --output notosansjp.ttf
    python -m fontTools.varLib.instancer "NotoEmoji[wght].ttf" wght=400 --output notoemoji.ttf
