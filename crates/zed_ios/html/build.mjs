import {build} from "esbuild"
import {readFile} from "node:fs/promises"
import {basename} from "node:path"

// The scanner and js-beautify disagree about tags inside raw text. Only the
// printer knows the actual indentation. Guard the pinned printers in memory
// and fail the build if a dependency update moves either allocation site.
function guard(source, marker, check) {
    const parts = source.split(marker)
    if (parts.length !== 2) throw new Error("Unrecognized formatter: " + marker)
    return parts[0] + check + "\n" + marker + parts[1]
}

const formatterLimits = {
    name: "formatter-limits",
    setup(builder) {
        const pending = new Set(["beautify-html.js", "beautify-css.js"])
        builder.onLoad({filter: /\/beautify\/beautify-(html|css)\.js$/}, async ({path}) => {
            let contents = await readFile(path, "utf8")
            if (basename(path) === "beautify-html.js") {
                contents = guard(contents, "this.indent_level++;", `
                    if (this.indent_level >= 128) throw new RangeError("Document trop complexe à formater")
                `)
            }
            contents = guard(contents, "this.__ensure_cache(column);", `
                if (result.length + column > 512) throw new RangeError("Document trop complexe à formater")
            `)
            contents = guard(contents, String.raw`var sweet_code = this.__lines.join('\n');`, `
                let size = this.__lines.length - 1
                for (const line of this.__lines) {
                    if (line.is_empty()) continue
                    size += this.get_indent_size(Math.max(0, line.__indent_count), line.__alignment_count)
                    for (const item of line.__items) size += item.length
                    if (size > 2 * 1024 * 1024) throw new RangeError("Résultat supérieur à 2 Mio")
                }
            `)
            pending.delete(basename(path))
            return {contents}
        })
        builder.onEnd(() => {
            if (pending.size) throw new Error("Missing formatter limits: " + [...pending].join(", "))
        })
    },
}

await build({
    entryPoints: ["service.js"], bundle: true, format: "iife", platform: "browser",
    target: "safari17", minify: true, legalComments: "inline", outfile: process.argv[2],
    plugins: [formatterLimits],
})
