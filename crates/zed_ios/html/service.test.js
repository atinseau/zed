import assert from "node:assert/strict"
import test from "node:test"
import "./service.js"

function request(op, text, cursor = text.length) {
    return JSON.parse(globalThis.htmlRequest(JSON.stringify({op, text, cursor})))
}

for (const [source, expected] of [
    ["<section>|", "<section>|</section>"],
    ["<section></|", "<section></section>|"],
    ["<section></se|", "<section></section>|"],
    ["<section>\n    </se|", "<section>\n</section>|"],
    ["🦀<section></se|>", "🦀<section></section|>"],
]) {
    test("close " + source, () => {
        const text = source.replace("|", "")
        const item = request("complete", text, source.indexOf("|")).items[0]
        assert.ok(item)
        const {start, end, insert, caret} = item
        const result = text.slice(0, start) + insert + text.slice(end)
        assert.equal(result, expected.replace("|", ""))
        assert.equal(start + caret, expected.indexOf("|"))
    })
}
