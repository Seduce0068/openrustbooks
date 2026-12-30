const CH1: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Chapter One</title></head>
<body>
<h1 id="top">Chapter One</h1>
<p>Hello from chapter one.</p>
<p><a id="to-ch2" href="ch2.xhtml">Go to chapter two</a></p>
<p><a id="to-ch2-part" href="ch2.xhtml#part">Go to chapter two part</a></p>
<p><a id="external-link" href="https://example.com">external link</a></p>
<p><a id="mailto-link" href="mailto:test@example.com">mail link</a></p>
<p><a id="bad-js" href="javascript:alert(1)">bad link</a></p>
<p><a id="missing" href="missing.xhtml">missing link</a></p>
<p><a id="ext-link" href="https://example.invalid/x">external</a></p>
<img id="pic" src="images/pic.png" alt="pic"/>
<img id="ext-img" src="https://example.invalid/x.png" alt="ext"/>
<script>window.__pwned = true;</script>
<p onclick="window.__pwned2 = true">click handler text</p>
</body>
</html>
"#;
const EVIL_SVG: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<?xml-stylesheet href="https://attacker.example/style.css" type="text/css"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
     width="20" height="20" onload="window.__pwned = 1">
<script>window.__pwned = 1;</script>
<rect width="20" height="20" fill="red"/>
<foreignObject><div onclick="window.__pwned = 1">x</div></foreignObject>
<image xlink:href="java&#10;script:window.__pwned = 1" width="1" height="1"/>
<set attributeName="onload" to="window.__pwned = 1" begin="0s"/>
<animate attributeName="href" values="javascript:window.__pwned = 1" begin="0s"/>
<use xlink:href="https://attacker.example/track.svg#x" width="1" height="1"/>
<image href="data:image/png;base64,AAAA" width="1" height="1"/>
<image href="images/pic.png" width="1" height="1"/>
</svg>
"#;
const CH2: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Chapter Two</title></head>
<body>
<h1 id="start">Chapter Two</h1>
<p>Second chapter text.</p>
<p>filler paragraph 0</p>
<p>filler paragraph 1</p>
<p>filler paragraph 2</p>
<p>filler paragraph 3</p>
<p>filler paragraph 4</p>
<p>filler paragraph 5</p>
<p>filler paragraph 6</p>
<p>filler paragraph 7</p>
<p>filler paragraph 8</p>
<p>filler paragraph 9</p>
<p>filler paragraph 10</p>
<p>filler paragraph 11</p>
<p>filler paragraph 12</p>
<p>filler paragraph 13</p>
<p>filler paragraph 14</p>
<p>filler paragraph 15</p>
<p>filler paragraph 16</p>
<p>filler paragraph 17</p>
<p>filler paragraph 18</p>
<p>filler paragraph 19</p>
<p>filler paragraph 20</p>
<p>filler paragraph 21</p>
<p>filler paragraph 22</p>
<p>filler paragraph 23</p>
<p>filler paragraph 24</p>
<p>filler paragraph 25</p>
<p>filler paragraph 26</p>
<p>filler paragraph 27</p>
<p>filler paragraph 28</p>
<p>filler paragraph 29</p>
<p>filler paragraph 30</p>
<p>filler paragraph 31</p>
<p>filler paragraph 32</p>
<p>filler paragraph 33</p>
<p>filler paragraph 34</p>
<p>filler paragraph 35</p>
<p>filler paragraph 36</p>
<p>filler paragraph 37</p>
<p>filler paragraph 38</p>
<p>filler paragraph 39</p>
<img id="tall" src="images/tall.png" alt="tall"/>
<img id="evil-svg" src="images/evil.svg" alt="evil svg"/>
<h2 id="part">Part Two</h2>
<p>Part two text.</p>
<p><a id="to-start" href="#start">Back to top of chapter two</a></p>
<p><a id="back" href="ch1.xhtml">Back to chapter one</a></p>
</body>
</html>
"##;
const CH1_EPUB2: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml">
<head><title>NCX Chapter One</title></head>
<body>
<h1 id="top">NCX Chapter One</h1>
<p>Hello from EPUB2 chapter one.</p>
</body>
</html>
"#;
const CH2_EPUB2: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml">
<head><title>NCX Chapter Two</title></head>
<body>
<h1 id="start">NCX Chapter Two</h1>
<p>Second EPUB2 chapter text.</p>
<h2 id="part">Part Two in EPUB2</h2>
<p>Part two text in EPUB2.</p>
</body>
</html>
"#;
const NAV: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Contents</title></head>
<body>
<nav epub:type="toc">
<ol>
<li><a href="ch1.xhtml">Chapter One</a></li>
<li><a href="ch2.xhtml#part">Chapter Two</a></li>
</ol>
</nav>
<nav epub:type="landmarks">
<ol>
<li><a epub:type="bodymatter" href="ch2.xhtml">Start Reading</a></li>
</ol>
</nav>
<nav epub:type="page-list">
<ol>
<li><a href="ch1.xhtml#top">1</a></li>
<li><a href="ch2.xhtml#part">2</a></li>
</ol>
</nav>
</body>
</html>
"#;
const OPF: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="pub-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Sample Book</dc:title>
    <dc:language>ja</dc:language>
    <dc:identifier id="pub-id">urn:uuid:00000000-0000-0000-0000-000000000001</dc:identifier>
    <meta property="dcterms:modified">2026-01-01T00:00:00Z</meta>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="pic" href="images/pic.png" media-type="image/png"/>
    <item id="tall" href="images/tall.png" media-type="image/png"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>
"#;
const NCX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
<head><meta name="dtb:uid" content="urn:uuid:00000000-0000-0000-0000-000000000002"/></head>
<docTitle><text>Sample Book EPUB2</text></docTitle>
<navMap>
  <navPoint id="ncx-ch1" playOrder="1">
    <navLabel><text>NCX Chapter One</text></navLabel>
    <content src="ch1.xhtml"/>
  </navPoint>
  <navPoint id="ncx-ch2" playOrder="2">
    <navLabel><text>NCX Chapter Two</text></navLabel>
    <content src="ch2.xhtml#part"/>
  </navPoint>
</navMap>
</ncx>
"#;
const OPF2: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="pub-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Sample Book EPUB2</dc:title>
    <dc:language>ja</dc:language>
    <dc:identifier id="pub-id">urn:uuid:00000000-0000-0000-0000-000000000002</dc:identifier>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>
"#;
const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;
const PNG_BYTES: [u8; 70] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xfc, 0xcf, 0xc0, 0x50, 0x0f, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xa9, 0x8c, 0x21, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82];
