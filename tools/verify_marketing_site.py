#!/usr/bin/env python3
from __future__ import annotations

import argparse
import ast
import importlib
import json
import re
import struct
import sys
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlparse
from xml.parsers import expat

import yaml

MODULE_DESCRIPTION = "Check every marketing page, discovery route and Sphinx delivery contract."

_build_marketing_site = importlib.import_module(
    ".build_marketing_site" if __package__ else "build_marketing_site", __package__ or None
)
BASE = _build_marketing_site.BASE
PAGES = _build_marketing_site.PAGES
ROOT = _build_marketing_site.ROOT
build = _build_marketing_site.build


class Page(HTMLParser):
    def __init__(self, source: str) -> None:
        super().__init__(convert_charrefs=True)
        self.ids: list[str] = []
        self.h1 = 0
        self.title = ""
        self.in_head = False
        self.in_title = False
        self.meta: dict[str | None, str | None] = {}
        self.robots: list[str] = []
        self.viewports: list[str] = []
        self.has_keywords_meta = False
        self.canonicals: list[str | None] = []
        self.refs: list[str] = []
        self.hrefs: list[str] = []
        self.json: list[object] = []
        self.in_json = False
        self.payload = ""
        self.forms = 0
        self.buttons: list[dict[str, str | None]] = []
        self.commands: dict[str, str | None] = {}
        self.feed(source)

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        a = dict(attrs)
        element_id = a.get("id")
        if element_id:
            self.ids.append(element_id)
        if tag == "head":
            self.in_head = True
        if tag == "h1":
            self.h1 += 1
        if tag == "title" and self.in_head:
            self.in_title = True
        if tag == "meta":
            meta_name = (a.get("name") or "").lower()
            if meta_name == "robots" and a.get("content"):
                self.robots.append(str(a["content"]))
            if meta_name == "viewport":
                self.viewports.append(str(a.get("content") or ""))
            if meta_name == "keywords":
                self.has_keywords_meta = True
            self.meta[a.get("name") or a.get("property")] = a.get("content", "")
        if tag == "link" and a.get("rel") == "canonical":
            self.canonicals.append(a.get("href"))
        href = a.get("href")
        src = a.get("src")
        if tag == "a" and href is not None:
            self.refs.append(href)
            self.hrefs.append(href)
        if tag in ("script", "img") and src:
            self.refs.append(src)
        if tag == "link" and a.get("rel") in ("stylesheet", "icon") and href is not None:
            self.refs.append(href)
        if tag == "script" and a.get("type") == "application/ld+json":
            self.in_json = True
            self.payload = ""
        if tag == "form":
            self.forms += 1
        if tag == "button":
            self.buttons.append(a)
        command = a.get("data-command")
        if command:
            self.commands[command] = a["data-status"]

    def handle_endtag(self, tag: str) -> None:
        if tag == "head":
            self.in_head = False
        if tag == "title":
            self.in_title = False
        if tag == "script" and self.in_json:
            self.json.append(json.loads(self.payload))
            self.in_json = False

    def handle_data(self, data: str) -> None:
        if self.in_title:
            self.title += data
        if self.in_json:
            self.payload += data


def reject_doctype(*_declaration: object) -> None:
    raise ValueError("DTD declarations are not allowed in a sitemap")


def sitemap_entries(path: Path) -> list[tuple[str, str | None]]:
    entries: list[tuple[str, str | None]] = []
    open_elements: list[tuple[str, list[str]]] = []
    current_loc: str | None = None
    current_lastmod: str | None = None

    def start(name: str, _attributes: dict[str, str]) -> None:
        nonlocal current_loc, current_lastmod
        if name.endswith("url"):
            current_loc = None
            current_lastmod = None
        open_elements.append((name, []))

    def text(data: str) -> None:
        if open_elements:
            open_elements[-1][1].append(data)

    def end(_name: str) -> None:
        nonlocal current_loc, current_lastmod
        name, chunks = open_elements.pop()
        value = "".join(chunks).strip()
        if name.endswith("loc"):
            current_loc = value
        elif name.endswith("lastmod"):
            current_lastmod = value
        elif name.endswith("url") and current_loc is not None:
            entries.append((current_loc, current_lastmod))

    parser = expat.ParserCreate()
    parser.StartDoctypeDeclHandler = reject_doctype
    parser.StartElementHandler = start
    parser.CharacterDataHandler = text
    parser.EndElementHandler = end
    parser.Parse(path.read_bytes(), True)
    return entries


def sitemap_locations(path: Path) -> set[str]:
    return {loc for loc, _ in sitemap_entries(path)}


def png_dimensions(path: Path) -> tuple[int, int]:
    """Return PNG (width, height) directly from the IHDR header."""
    data = path.read_bytes()
    if len(data) < 24 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise ValueError(f"{path} is not a valid PNG file")
    width, height = struct.unpack(">II", data[16:24])
    return int(width), int(height)


def _conf_ast_dicts(root: Path, names: set[str]) -> dict[str, dict[str, str]]:
    tree = ast.parse((root / "docs/conf.py").read_text(encoding="utf-8"))
    found: dict[str, dict[str, str]] = {}
    for node in tree.body:
        target_name: str | None = None
        value_node: ast.AST | None = None
        if isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
            target_name = node.target.id
            value_node = node.value
        elif isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name):
            target_name = node.targets[0].id
            value_node = node.value
        if target_name in names and value_node is not None:
            parsed = ast.literal_eval(value_node)
            if isinstance(parsed, dict):
                found[target_name] = {str(k): str(v) for k, v in parsed.items()}
    return found


def conf_seo_maps(root: Path) -> tuple[dict[str, str], dict[str, str]]:
    """Extract literal PAGE_DESCRIPTIONS and PAGE_TITLES mappings from docs/conf.py."""
    found = _conf_ast_dicts(root, {"PAGE_DESCRIPTIONS", "PAGE_TITLES"})
    return found.get("PAGE_DESCRIPTIONS", {}), found.get("PAGE_TITLES", {})


def conf_canonical_overrides(root: Path) -> dict[str, str]:
    """Extract literal CANONICAL_OVERRIDES mapping from docs/conf.py."""
    found = _conf_ast_dicts(root, {"CANONICAL_OVERRIDES"})
    return found.get("CANONICAL_OVERRIDES", {})


def _dangling_schema_refs(payloads: list[object]) -> list[str]:
    defined_ids: set[str] = set()
    ref_ids: set[str] = set()

    def walk(node: object) -> None:
        if isinstance(node, dict):
            node_id = node.get("@id")
            if isinstance(node_id, str):
                if "@type" in node:
                    defined_ids.add(node_id)
                elif set(node.keys()) == {"@id"}:
                    ref_ids.add(node_id)
            for value in node.values():
                walk(value)
        elif isinstance(node, list):
            for item in node:
                walk(item)

    for payload in payloads:
        if isinstance(payload, dict) and payload.get("@context") == "https://schema.org":
            walk(payload.get("@graph"))
    return sorted(ref_ids - defined_ids)


def _validate_social_and_jsonld(
    label: str,
    page: Page,
    *,
    expected_url: str,
    expected_image: str,
    png_size: tuple[int, int],
    required_schema_types: set[str],
) -> list[str]:
    errors: list[str] = []
    width, height = png_size
    if page.meta.get("og:url") != expected_url:
        errors.append(f"{label}: wrong Open Graph URL")
    if page.meta.get("og:image") != expected_image:
        errors.append(f"{label}: wrong og:image")
    if page.meta.get("og:image:type") != "image/png":
        errors.append(f"{label}: missing og:image:type")
    if page.meta.get("og:image:width") != str(width) or page.meta.get("og:image:height") != str(height):
        errors.append(f"{label}: og:image dimensions must match {width}x{height}")
    if not page.meta.get("og:image:alt"):
        errors.append(f"{label}: missing og:image:alt")
    if page.meta.get("twitter:card") != "summary_large_image":
        errors.append(f"{label}: wrong twitter:card")
    if not page.meta.get("twitter:title") or not page.meta.get("twitter:description"):
        errors.append(f"{label}: missing twitter title or description")
    if page.meta.get("twitter:image") != expected_image:
        errors.append(f"{label}: wrong twitter:image")
    if not page.meta.get("twitter:image:alt"):
        errors.append(f"{label}: missing twitter:image:alt")

    graph_types: set[str] = set()
    valid_graph = False
    for payload in page.json:
        if isinstance(payload, dict) and payload.get("@context") == "https://schema.org":
            graph = payload.get("@graph")
            if (
                isinstance(graph, list)
                and graph
                and all(isinstance(n, dict) and isinstance(n.get("@type"), str) for n in graph)
            ):
                valid_graph = True
                graph_types.update(str(n["@type"]) for n in graph)
    if not valid_graph:
        errors.append(f"{label}: structured data must use Schema.org @graph")
    elif not required_schema_types.issubset(graph_types):
        missing = sorted(required_schema_types - graph_types)
        errors.append(f"{label}: structured data missing types {missing}")
    dangling = _dangling_schema_refs(page.json)
    if dangling:
        errors.append(f"{label}: dangling structured data @id references {dangling}")
    return errors


def _validate_sphinx_output(
    root: Path,
    built_dir: Path,
    *,
    expected_image: str,
    png_size: tuple[int, int],
) -> list[str]:
    errors: list[str] = []
    if (built_dir / "_sources").exists():
        errors.append("sphinx: _sources directory must not be emitted (set html_copy_source = False)")
    canonical_overrides = conf_canonical_overrides(root)
    titles: set[str] = set()
    descriptions: set[str] = set()
    for doc in sorted((root / "docs").glob("*.rst")):
        if doc.stem == "index":
            continue
        html_path = built_dir / f"{doc.stem}.html"
        if not html_path.is_file():
            errors.append(f"sphinx: missing built doc page {doc.stem}.html")
            continue
        page = Page(html_path.read_text(encoding="utf-8"))
        if len(page.viewports) != 1:
            errors.append(f"{doc.stem}.html: expected 1 viewport meta tag, got {len(page.viewports)}")
        if any(href == "index.html" or href.startswith("index.html#") for href in page.hrefs):
            errors.append(f"{doc.stem}.html: found non-canonical href='index.html' link")
        title = re.sub(r"\s+", " ", page.title).strip()
        if not title or len(title) > 60:
            errors.append(f"{doc.stem}.html: title length {len(title)} outside 1..60 ({title!r})")
        if title in titles:
            errors.append(f"{doc.stem}.html: duplicate title {title!r}")
        titles.add(title)
        description = (page.meta.get("description") or "").strip()
        if not 80 <= len(description) <= 165:
            errors.append(f"{doc.stem}.html: description length {len(description)} outside 80..165")
        if description in descriptions:
            errors.append(f"{doc.stem}.html: duplicate description")
        descriptions.add(description)
        expected_url = canonical_overrides.get(doc.stem, f"{BASE}{doc.stem}.html")
        if page.canonicals != [expected_url]:
            errors.append(f"{doc.stem}.html: wrong canonical {page.canonicals} (expected {expected_url!r})")
        if page.has_keywords_meta:
            errors.append(f"{doc.stem}.html: deprecated meta keywords present")
        required_types = {"TechArticle", "BreadcrumbList", "WebSite", "ImageObject", "SoftwareApplication"}
        if doc.stem == "faq":
            required_types.add("FAQPage")
        errors.extend(
            _validate_social_and_jsonld(
                f"{doc.stem}.html",
                page,
                expected_url=expected_url,
                expected_image=expected_image,
                png_size=png_size,
                required_schema_types=required_types,
            )
        )

    search_path = built_dir / "search.html"
    if search_path.is_file():
        search_page = Page(search_path.read_text(encoding="utf-8"))
        if len(search_page.robots) != 1 or "noindex" not in search_page.robots[0]:
            errors.append(f"search.html: expected single noindex robots meta, got {search_page.robots}")
        if any(href == "index.html" or href.startswith("index.html#") for href in search_page.hrefs):
            errors.append("search.html: found non-canonical href='index.html' link")
    genindex_path = built_dir / "genindex.html"
    if genindex_path.is_file():
        genindex_page = Page(genindex_path.read_text(encoding="utf-8"))
        if genindex_page.robots != ["noindex,follow"]:
            errors.append(f"genindex.html: expected ['noindex,follow'], got {genindex_page.robots}")
        if any(href == "index.html" or href.startswith("index.html#") for href in genindex_page.hrefs):
            errors.append("genindex.html: found non-canonical href='index.html' link")
    return errors


def validate(root: Path = ROOT, built_dir: Path | None = None) -> list[str]:
    site = built_dir or root / "docs/site"
    errors: list[str] = []
    titles: set[str] = set()
    descriptions: set[str | None] = set()
    png_size = png_dimensions(site / "assets/competitor-card.png")
    expected_image = BASE + "assets/competitor-card.png"

    for route, _title, _description, _heading, key in PAGES:
        path = site / route / "index.html"
        if not path.is_file():
            errors.append(f"missing page: {route}")
            continue
        source = path.read_text()
        page = Page(source)
        title = re.sub(r"\s+", " ", page.title).strip()
        if page.h1 != 1:
            errors.append(f"{route}: expected one h1")
        if not title or title in titles:
            errors.append(f"{route}: missing/duplicate title")
        elif len(title) > 60:
            errors.append(f"{route}: title exceeds 60 chars ({len(title)}: {title!r})")
        titles.add(title)
        description = (page.meta.get("description") or "").strip()
        if not description or description in descriptions:
            errors.append(f"{route}: missing/duplicate description")
        elif not 80 <= len(description) <= 165:
            errors.append(f"{route}: description length {len(description)} outside 80..165")
        descriptions.add(description)
        if page.canonicals != [BASE + route]:
            errors.append(f"{route}: wrong canonical")
        if page.meta.get("robots") != "index,follow":
            errors.append(f"{route}: indexing policy changed")
        if len(page.ids) != len(set(page.ids)):
            errors.append(f"{route}: duplicate element IDs")
        if not page.json:
            errors.append(f"{route}: missing structured data")
        if page.forms:
            errors.append(f"{route}: local planner must not submit a form")
        if "{{" in source:
            errors.append(f"{route}: unresolved template placeholder")
        if re.search(r"\*\([^)]+\)\*", source):
            errors.append(f"{route}: literal Markdown emphasis leaked into HTML")
        if any(a.get("type") != "button" for a in page.buttons):
            errors.append(f"{route}: implicit submit button")
        if not route:
            required_schema = {
                "WebPage",
                "WebSite",
                "ImageObject",
                "SoftwareApplication",
                "SoftwareSourceCode",
                "FAQPage",
            }
        elif key in _build_marketing_site.ARTICLE_ROUTE_KEYS:
            required_schema = {
                "WebPage",
                "WebSite",
                "ImageObject",
                "SoftwareApplication",
                "BreadcrumbList",
                "TechArticle",
            }
        else:
            required_schema = {"WebPage", "WebSite", "ImageObject", "BreadcrumbList"}
        errors.extend(
            _validate_social_and_jsonld(
                route or "/",
                page,
                expected_url=BASE + route,
                expected_image=expected_image,
                png_size=png_size,
                required_schema_types=required_schema,
            )
        )
        for ref in page.refs:
            u = urlparse(ref)
            if u.scheme or u.netloc:
                if u.scheme not in ("https", "mailto"):
                    errors.append(f"{route}: unsafe link scheme {ref}")
                if built_dir and ref.startswith(BASE):
                    target = built_dir / unquote(ref[len(BASE) :].split("#")[0])
                else:
                    continue
            else:
                target = (path.parent / unquote(u.path)).resolve() if u.path else path
            if target.is_dir():
                target = target / "index.html"
            if not target.is_file():
                errors.append(f"{route}: missing linked file {ref}")
                continue
            if u.fragment and target.suffix == ".html" and unquote(u.fragment) not in Page(target.read_text()).ids:
                errors.append(f"{route}: missing linked anchor {ref}")
    matrix = yaml.safe_load((root / "docs/command-matrix.yml").read_text())
    catalogue = site / "commands/index.html"
    if catalogue.exists():
        expected = {c["name"]: c["status"] for c in matrix["commands"]}
        if Page(catalogue.read_text()).commands != expected:
            errors.append("catalogue differs from authoritative matrix")
    canonical_overrides = conf_canonical_overrides(root)
    entries = sitemap_entries(site / "sitemap.xml")
    locations = {loc for loc, _ in entries}
    for loc, lastmod in entries:
        if not lastmod or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", lastmod):
            errors.append(f"sitemap entry {loc} missing ISO lastmod date")
    for route, *_ in PAGES:
        if BASE + route not in locations:
            errors.append(f"sitemap missing {route}")
    for doc in (root / "docs").glob("*.rst"):
        if doc.stem == "index":
            continue
        doc_url = BASE + doc.stem + ".html"
        if doc.stem in canonical_overrides:
            if doc_url in locations:
                errors.append(f"sitemap must exclude canonicalized doc {doc.name}")
        elif doc_url not in locations:
            errors.append(f"sitemap missing {doc.name}")
    if any(not s.startswith(BASE) for s in locations):
        errors.append("sitemap has foreign canonical host")
    llms_path = site / "llms.txt"
    if not llms_path.is_file() or not llms_path.read_text(encoding="utf-8").strip():
        errors.append("missing or empty llms.txt")
    elif (root / "llms.txt").read_text(encoding="utf-8") != (root / "docs/site/llms.txt").read_text(encoding="utf-8"):
        errors.append("root llms.txt differs from docs/site/llms.txt")
    conf_descs, conf_titles = conf_seo_maps(root)
    for doc in sorted((root / "docs").glob("*.rst")):
        if doc.stem == "index":
            continue
        desc = conf_descs.get(doc.stem, "")
        title = conf_titles.get(doc.stem, "")
        if not 80 <= len(desc) <= 165:
            errors.append(f"docs/conf.py PAGE_DESCRIPTIONS[{doc.stem!r}] length {len(desc)} outside 80..165")
        if not 1 <= len(title) <= 60:
            errors.append(f"docs/conf.py PAGE_TITLES[{doc.stem!r}] length {len(title)} outside 1..60")
    config = yaml.safe_load((root / ".readthedocs.yaml").read_text())
    if "rust" in config["build"]["tools"]:
        errors.append("docs must not request an unnecessary Rust toolchain")
    if not config["sphinx"].get("fail_on_warning"):
        errors.append("strict docs gate disabled")
    if "deploy_to_sphinx" not in (root / "docs/conf.py").read_text():
        errors.append("marketing output is not connected to Sphinx")
    js = (site / "assets/site.js").read_text()
    for needle in ["fetch(", "XMLHttpRequest", "localStorage", "sessionStorage", ".innerHTML", "eval("]:
        if needle in js:
            errors.append(f"planner must not use {needle}")
    home = (site / "index.html").read_text()
    for term in ["not a full Picard suite", "Small-fixture results", "evidence/", "commands/", "evaluate/"]:
        if term not in home:
            errors.append(f"home omits required visible scope/navigation: {term}")
    if build(root, check=True):
        errors.append("generated site is stale")
    if built_dir is not None:
        errors.extend(_validate_sphinx_output(root, built_dir, expected_image=expected_image, png_size=png_size))
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=MODULE_DESCRIPTION)
    parser.add_argument("--built-dir", type=Path)
    args = parser.parse_args()
    errors = validate(built_dir=args.built_dir)
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 1
    print("Marketing site: all pages, catalogue, sitemap, privacy and delivery checks passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
