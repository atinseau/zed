import assert from "node:assert/strict"
import test from "node:test"
import {execFileSync} from "node:child_process"
import vm from "node:vm"

const bundle = execFileSync(process.execPath, ["build.mjs"], {
    cwd: new URL(".", import.meta.url), encoding: "utf8",
})
const {htmlRequest} = vm.runInNewContext(bundle + ";globalThis")


function request(op, text, cursor = text.length) {
    return JSON.parse(htmlRequest(JSON.stringify({op, text, cursor})))
}

for (const [source, expected] of [
    ["<section>|", "<section>|</section>"],
    ["<section></|", "<section></section>|"],
    ["<section></se|", "<section></section>|"],
    ["<section>\n    </se|", "<section>\n</section>|"],
    ["🦀<section></se|>", "🦀<section></section|>"],
    ["<section></|se>", "<section></section|>"],
    ["<section></|  >", "<section></section|  >"],
    ["<section></| <p>", "<section></section>| <p>"],
    ["<section></|se", "<section></section>|"],
    ["<section>\n  </s|e>", "<section>\n</section|>"],
    ["<section>\n  </|se", "<section>\n</section>|"],
    ["<section>\n  </|se  >", "<section>\n</section|  >"],
]) {
    test("close " + source, () => {
        const text = source.replace("|", "")
        const {items} = request("complete", text, source.indexOf("|"))
        assert.ok(items.length)
        for (const {start, end, insert, caret} of items) {
            const result = text.slice(0, start) + insert + text.slice(end)
            assert.equal(result, expected.replace("|", ""))
            assert.equal(start + caret, expected.indexOf("|"))
        }
    })
}

test("close only the enclosing literal element at a matching end tag prefix", () => {
    for (const [source, expected] of [
        ["<textarea>hello</tex|", "<textarea>hello</textarea>|"],
        ["<title>Page</ti|", "<title>Page</title>|"],
        ["<TITLE>🦀<br/>\n   </tI|>", "<TITLE>🦀<br/>\n   </TITLE|>"],
        ["<textarea>\n    </te|x  >", "<textarea>\n    </textarea|  >"],
        ["<template><title>Page</|", "<template><title>Page</title>|"],
        ["<title>Page</ti|tle>", "<title>Page</title|>"],
        ["<script>if (a < b) f()</sc|", "<script>if (a < b) f()</script>|"],
        ["<style>form\n:disabled{opacity:.5}</st|yle", "<style>form\n:disabled{opacity:.5}</style>|"],
        ["<iframe><div></|", "<iframe><div></iframe>|"],
    ]) {
        const text = source.replace("|", "")
        for (const op of ["auto", "complete"]) {
            const {items} = request(op, text, source.indexOf("|"))
            assert.equal(items.length, 1, source)
            const [{start, end, insert, caret}] = items
            assert.equal(text.slice(0, start) + insert + text.slice(end), expected.replace("|", ""), source)
            assert.equal(start + caret, expected.indexOf("|"), source)
        }
    }
})

test("keep unrelated literal markup masked during completion", () => {
    for (const source of [
        "<title>Page <di|",
        "<section><textarea>hello</sec|",
        "<title>Page</ti|me>",
        "<textarea>hello</te| xtarea>",
        "<title>Page</ti| more</title>",
        "<title>Page</ti|</title>",
        "<plaintext>hello</pl|",
        "<script><!--<script>hello</scr|",
    ]) {
        for (const op of ["auto", "complete"]) {
            assert.deepEqual(request(op, source.replace("|", ""), source.indexOf("|")).items, [], source)
        }
    }
})

test("skip both automatic closing edits when the opening tag already has a match", () => {
    for (const source of [
        "<section>|</section>",
        "<section>|text</SECTION>",
        '🦀<section id="a">|\n<section></section>\n</section>',
    ]) {
        const {items} = request("complete", source.replace("|", ""), source.indexOf("|"))
        assert.deepEqual(items, [], source)
    }
    const text = "<section><section></section>"
    const {items} = request("complete", text, "<section>".length)
    assert.ok(items.some(item => item.insert === "</section>"))
})

test("skip closing edits that would leave a separated tag name behind", () => {
    for (const source of [
        "<section></| se>",
        "🦀<section>\n  </|\tse>",
        "<section></|\nse",
        "<section></s|e ction>",
    ]) {
        const {items} = request("complete", source.replace("|", ""), source.indexOf("|"))
        assert.deepEqual(items, [], source)
    }
})

for (const [source, label, expected] of [
    ['<input |name="email">', "disabled", '<input disabled| name="email">'],
    ['🦀<img |src="photo">', "alt", '🦀<img alt="|" src="photo">'],
    ['<input | name="email">', "disabled", '<input disabled| name="email">'],
    ['<img a|lt="photo">', "alt", '<img alt|="photo">'],
    ['<img S|RC="photo.jpg">', "src", '<img src|="photo.jpg">'],
    ['<img SRC="a"><img sr|>', "src", '<img SRC="a"><img src="|">'],
    ['<div data-k></div><div data-K data-|>', "data-k", '<div data-k></div><div data-K data-k="|">'],
    ["<img |/>", "alt", '<img alt="|"/>'],
    ["<input |", "disabled", "<input disabled|"],
    ['<div data-user></div><div data-u|="42"></div>', "data-user", '<div data-user></div><div data-user|="42"></div>'],
    ["🦀<div data-us|er  = '42'>", "data-user", "🦀<div data-user|  = '42'>"],
    ['<div data-| = "42">', "data-", '<div data-| = "42">'],
    ['<div data-|>', "data-", '<div data-|="">'],
    ['<div data-item$1></div><div data-it| data-item="old"></div>', "data-item$1", '<div data-item$1></div><div data-item$1="|" data-item="old"></div>'],
    ['<div data-${1:🦀}$0></div><div data-|="42">', "data-${1:🦀}$0", '<div data-${1:🦀}$0></div><div data-${1:🦀}$0|="42">'],
    ['<input type= |"email">', "text", '<input type= "text"|>'],
    ["<input type=|  'email' disabled>", "text", "<input type=  'text'| disabled>"],
    ["<input type=|'email'>", "text", "<input type='text'|>"],
    ["<input type= | email/>", "text", '<input type=  "text"|/>'],
    ["<input type='te|l'>", "text", "<input type='text|'>"],
    ["<p>&am|;</p>", "&amp;", "<p>&amp;|</p>"],
    ['🦀<p title="&am|p;">', "&amp;", '🦀<p title="&amp;|">'],
    ["<|>", "!DOCTYPE", "<!DOCTYPE html|>"],
    ["<|  >", "!DOCTYPE", "<!DOCTYPE html|  >"],
]) {
    test("complete " + label + " in " + source, () => {
        const text = source.replace("|", "")
        const {items} = request("complete", text, source.indexOf("|"))
        const item = items.find(item => item.label === label)
        assert.ok(item)
        const result = text.slice(0, item.start) + item.insert + text.slice(item.end)
        assert.equal(result, expected.replace("|", ""))
        assert.equal(item.start + item.caret, expected.indexOf("|"))
    })
}

test("skip other attributes on the same tag regardless of ASCII case", () => {
    for (const [source, label] of [
        ['<img |SRC="photo.jpg">', "src"],
        ['<img sr| sRc="photo.jpg">', "src"],
        ['<img SrC="photo.jpg" sr|>', "src"],
        ['<img s|rc="a" SRC="b">', "src"],
        ['<img s|rc="a" src="b">', "src"],
        ['<input dis| DISABLED>', "disabled"],
        ['<div data-user></div><div data-u| DATA-User="42">', "data-user"],
        ['<div data-item$1></div><div data-it| DATA-Item$1="old">', "data-item$1"],
        ['<button oncli| ONCLICK="click()">', "onclick"],
    ]) {
        const {items} = request("complete", source.replace("|", ""), source.indexOf("|"))
        assert.ok(!items.some(item => item.label === label), source)
    }
})

test("skip completions with ambiguous suffixes", () => {
    for (const [source, label] of [
        ['<img a|"user">', "alt"],
        ['<input type= |name="user">', "text"],
        ['<input type=|"email><p>body</p>', "text"],
        ['<input type= |"email""other">', "text"],
        ['<input type=te|" disabled>', "text"],
        ['<input type=te| "email">', "text"],
        ["<p>&am|biguous</p>", "&amp;"],
        ['<|div class="user">', "!DOCTYPE"],
    ]) {
        const {items} = request("complete", source.replace("|", ""), source.indexOf("|"))
        assert.ok(!items.some(item => item.label === label), source)
    }
})

test("match attribute values without their insertion quotes", () => {
    for (const quote of ["", '"', "'"]) {
        const source = `<input type=${quote}te|${quote}>`
        const text = source.replace("|", "")
        const {items} = request("complete", text, source.indexOf("|"))
        for (const label of ["text", "tel"]) {
            const item = items.find(item => item.label === label)
            assert.ok(item, source + " → " + label)
            const result = text.slice(0, item.start) + item.insert + text.slice(item.end)
            const delimiter = quote || '"'
            assert.equal(result, `<input type=${delimiter}${label}${delimiter}>`)
            assert.equal(item.caret, item.insert.length)
        }
    }
})

test("normalize a long nonmatching attribute prefix independently of candidate count", () => {
    const typed = "X".repeat(8192)
    const context = vm.createContext({typed})
    vm.runInContext(bundle, context)
    vm.runInContext(`
        const lower = String.prototype.toLowerCase
        globalThis.scans = 0
        String.prototype.toLowerCase = function() {
            if (String(this) === typed) globalThis.scans++
            return lower.call(this)
        }
    `, context)
    function scans(count) {
        const names = Array.from({length: count}, (_, index) => "data-" + index)
        const text = `<div ${names.join(" ")}></div><div ${typed}`
        context.scans = 0
        const response = context.htmlRequest(JSON.stringify({op: "complete", text, cursor: text.length}))
        assert.deepEqual(JSON.parse(response).items, [])
        return context.scans
    }
    assert.equal(scans(512), scans(1))
})

test("reject repeated deep mismatches before parsing and serve the next request", () => {
    const malformed = "<div>".repeat(129) + "</aside>".repeat(129)
    for (const operation of ["check", "complete", "auto"]) {
        assert.match(request(operation, malformed).error, /complexe/)
        assert.deepEqual(request("check", "<section></section>").items, [])
        assert.ok(request("complete", "<di").items.some(item => item.label === "div"))
    }
    const shallow = "<div><img/><br></div>".repeat(200)
    assert.deepEqual(request("check", shallow).items, [])
})

test("reject excessive indentation before formatting", () => {
    const nested = "<div>".repeat(1500) + "</div>".repeat(1500)
    assert.match(request("format", nested).error, /complexe/)
    const wide = "<div>".repeat(100) + "<br>".repeat(30000)
    assert.match(request("format", wide).error, /complexe/)
    const shallow = "<div><img/><br></div>".repeat(200)
    assert.ok(request("format", shallow).formatted)
})

test("bound the formatter's actual indentation when raw text hides closing tags", () => {
    for (const tag of ["textarea", "pre"]) {
        const source = `<div><${tag}></div></${tag}>`
        assert.match(request("format", source.repeat(129) + "<hr>").error, /complexe/)
        assert.ok(request("format", source.repeat(128) + "<hr>").formatted.includes(source.slice(5)))
    }
})

test("round-trip markup-like text in titles and other literal HTML bodies", () => {
    for (const tag of ["title", "TITLE", "iframe", "xmp", "noembed", "noframes", "noscript", "plaintext"]) {
        const body = "  Use <br/> here 🦀\n&lt;em&gt;  "
        const element = `<${tag}>${body}</${tag}>`
        const source = "<div><div>" + element + "</div></div>"
        const {formatted} = request("format", source)
        assert.ok(formatted.startsWith("<div>\n  <div>"), tag)
        assert.ok(formatted.includes(element), tag)
        assert.equal(request("format", formatted).formatted, formatted, tag)
    }
    const source = "<title>Use <br/> here</title>"
    assert.equal(request("format", source).formatted, source)
})

test("preserve exact protected bodies while formatting the surrounding HTML", () => {
    for (const [tag, body] of [
        ["textarea", "  \nabc"],
        ["TEXTAREA", "\t \n \t\n🦀<script>\n\t "],
        ["pre", "  \n\t <em>abc</em>\n  "],
        ["pre", " \n<pre> \nA</pre>\t \n<textarea> \nB</textarea>"],
        ["textarea", "\t \n  \n\t"],
        ["script", " ".repeat(129) + "\nalert('🦀')"],
        ["style", "\t \n" + "a{}".repeat(129)],
        ["script", "\t \n// " + "x".repeat(16384)],
    ]) {
        const element = `<${tag} data-end=">">${body}</${tag}>`
        const {formatted} = request("format", "<div><div>" + element + "</div></div>")
        assert.ok(formatted.startsWith("<div>\n  <div>"), tag)
        assert.ok(formatted.includes(element), tag)
        assert.equal(request("format", formatted).formatted, formatted)
    }
    const source = "<pre>\t \nA</pre><textarea>  \nB</textarea><pre>  \nC"
    const {formatted} = request("format", source)
    for (const body of ["\t \nA", "  \nB", "  \nC"]) assert.ok(formatted.includes(body))
})

test("preserve embedded code and CSS descendant combinators even in short documents", () => {
    for (const element of [
        "<style>a{color:red}</style>",
        "<style>form\n:disabled{opacity:.5}</style>",
        "<STYLE>form\t:disabled{opacity:.5}</STYLE>",
        '<script type="text/css">form\r\n:disabled{opacity:.5}</script>',
        '<script type="text/html"><input value=kg/></script>',
        "<script>  \nconst text = `first\nsecond`;\n  </script>",
        "<script><!--<script>example</script>  text <br/> --></script>",
    ]) {
        const source = "<div><div>" + element + "</div></div>"
        const {formatted} = request("format", source)
        assert.ok(formatted.startsWith("<div>\n  <div>"), element)
        assert.ok(formatted.includes(element), element)
        assert.equal(request("format", formatted).formatted, formatted, element)
    }
})

test("preserve deeply nested embedded CSS without running the CSS formatter", () => {
    const body = "a{".repeat(129) + "color:red" + "}".repeat(129)
    for (const tag of ["style", 'script type="text/css"']) {
        const source = `<${tag}>${body}</${tag.split(" ")[0]}>`
        assert.ok(request("format", source).formatted.includes(`>${body}</`))
    }
})

test("refuse formatting that turns an unquoted attribute's final slash into a tag delimiter", () => {
    for (const source of [
        "<input value=kg/>",
        "<img src=/photos/>",
        "<html lang=en/><body></body></html>",
        "<template><img src=photos//></template>",
    ]) {
        const result = request("format", source)
        assert.equal(result.formatted, undefined, source)
        assert.match(result.error, /attribut/, source)
    }
    for (const source of ['<input value="kg/"/>', "<img src='/photos/'/>", "<img src=/photos/ />"]) {
        const {formatted} = request("format", source)
        assert.equal(formatted, source.replace(/ *\/>$/, " />"))
    }
    assert.equal(request("format", "<img src=/>").formatted, "<img src= />")
})

test("format keeps the BOM and significant leading Unicode whitespace", () => {
    for (const [prefix, body] of [
        ["\uFEFF", "<!doctype html><p>café</p>"],
        ["\u00A0", "prix"],
        [" \u2002\n\u00A0 ", "prix"],
        ["\uFEFF\u00A0", ""],
    ]) {
        const {formatted} = request("format", prefix + body)
        assert.equal(formatted, prefix + request("format", body).formatted)
        assert.equal(request("format", formatted).formatted, formatted)
    }
})

test("reject unsavable formatted output", () => {
    const source = "<div>".repeat(90) + "<hr>".repeat(12500) + "</div>".repeat(90)
    assert.match(request("format", source).error, /2 Mio/)
    const body = "<div>".repeat(90) + "<hr>".repeat(11000) + "</div>".repeat(90)
    const remaining = 2 * 1024 * 1024 - Buffer.byteLength(request("format", body).formatted)
    const prefix = "\u00A0".repeat(Math.floor(remaining / 2))
    assert.match(request("format", "\uFEFF" + prefix + body).error, /2 Mio/)
    const textarea = "<textarea>" + " ".repeat(remaining) + "\nx</textarea>"
    assert.match(request("format", body + textarea).error, /2 Mio/)
})

test("check literal HTML content without hiding unclosed tags outside it", () => {
    for (const source of [
        "<textarea><div></textarea>",
        "<title><div></title>",
        "<template><TEXTAREA>🦀\n<script></TEXTAREA></template>",
        "<section><textarea></section><b></textarea></section>",
        "<iframe><div></iframe>",
    ]) {
        assert.deepEqual(request("check", source).items, [], source)
        const text = source + "\n<div>"
        const start = text.lastIndexOf("<div>")
        const line = text.split("\n").length
        assert.deepEqual(request("check", text).items, [
            {start, end: start, label: "L" + line + " · <div> non fermée"},
        ], source)
    }
})

test("complete around literal markup without losing matching tags or UTF-16 offsets", () => {
    for (const literal of ["<textarea><script></textarea>", "<title>🦀\n<style></title>"]) {
        const opening = "<section>"
        const balanced = opening + literal + "</section>"
        assert.deepEqual(request("complete", balanced, opening.length).items, [])
        const prefix = "🦀\n" + literal + "\n  <"
        for (const op of ["auto", "complete"]) {
            const text = prefix + (op === "auto" ? "" : "di")
            const {items} = request(op, text)
            const item = items.find(item => item.label === "div")
            assert.ok(item, text)
            assert.equal(text.slice(0, item.start) + item.insert + text.slice(item.end), prefix + "div")
        }
    }
})

test("enforce the nesting limit when apparent closing tags are literal text", () => {
    const source = "<div><textarea></div></textarea>"
    for (const op of ["check", "complete", "auto"]) {
        assert.match(request(op, source.repeat(129)).error, /complexe/)
    }
    assert.deepEqual(request("check", source + "</div>").items, [])
})

test("keep parse errors and real markup diagnostics around literal text", () => {
    const text = "<textarea><div>"
    const {items} = request("check", text)
    assert.ok(items.some(item => item.code === "eof-in-element-that-can-contain-only-text"))
    assert.ok(items.some(item => item.label.includes("<textarea> non fermée")))
    assert.ok(!items.some(item => item.label.includes("<div>")))
    const svg = "<svg><title><b></title></svg>"
    assert.ok(request("check", svg).items.some(item => item.label.includes("<b> non fermée")))
})

test("French diagnostics keep the parse5 code and UTF-16 position", () => {
    const text = "🦀\n<title"
    const issue = request("check", text).items.find(item => item.code === "eof-in-tag")
    assert.equal(issue.label, "L2 · Balise incomplète en fin de fichier")
    assert.equal(issue.start, text.length)
    const duplicate = request("check", "<img src='a' src='b'>").items[0]
    assert.equal(duplicate.label, "L1 · Attribut en double")
    assert.equal(duplicate.code, "duplicate-attribute")
})
