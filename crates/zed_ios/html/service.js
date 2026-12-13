import {CompletionItemKind, getLanguageService, ScannerState, TokenType} from 'vscode-html-languageservice'
import {TextDocument} from 'vscode-languageserver-textdocument'
import {html as htmlSyntax, Parser, parseFragment} from 'parse5'

const service=getLanguageService()
const optional=new Set("html head body p li dt dd rt rp optgroup option colgroup thead tbody tfoot tr td th".split(" "))

function completion(label, start, end, snippet) {
    // Attribute names learned from the document can contain literal dollar
    // signs. Only expand the exact templates emitted by the HTML service.
    if (snippet === label + '="$1"') {
        return {label, start, end, insert: label + '=""', caret: label.length + 2}
    }
    if (label === "data-" && snippet === 'data-$1="$2"') {
        return {label, start, end, insert: 'data-=""', caret: label.length}
    }
    if (label.startsWith("</") && snippet === "$0" + label) {
        return {label, start, end, insert: label, caret: 0}
    }
    return {label, start, end, insert: snippet, caret: snippet.length}
}

function prefix(value) {
    return value.replace(/^\s*<?\/?/, "").toLowerCase()
}

function afterWhitespace(text, offset) {
    return text.slice(offset).match(/[^\t\n\f\r ]/)?.[0] ?? ""
}

function attributeName(name) {
    return name.replace(/[A-Z]/g, letter => letter.toLowerCase())
}

// The service keeps attribute spelling and collapses exact duplicates. Scan
// the tag once so only the token being replaced is exempt from the check.
function otherAttributes(text, tagStart, start, end) {
    const names = new Set()
    const scanner = service.createScanner(text, tagStart, undefined, true)
    for (let token = scanner.scan(); token !== TokenType.EOS; token = scanner.scan()) {
        if (token === TokenType.StartTagClose || token === TokenType.StartTagSelfClose) break
        if (token !== TokenType.AttributeName) continue
        if (scanner.getTokenOffset() === start && scanner.getTokenEnd() === end) continue
        names.add(attributeName(scanner.getTokenText()))
    }
    return names
}

// Before a value the service can return an empty edit anywhere in the
// whitespace after '='. Scan once for the full token, including its quotes.
function attributeValue(text, start) {
    const scanner = service.createScanner(text, start, ScannerState.BeforeAttributeValue)
    let token = scanner.scan()
    if (token === TokenType.Whitespace) token = scanner.scan()
    if (token !== TokenType.AttributeValue) {
        if (![TokenType.EOS, TokenType.StartTagClose, TokenType.StartTagSelfClose].includes(token)) return false
        return {start, end: start, quote: '"'}
    }
    start = scanner.getTokenOffset()
    const end = scanner.getTokenEnd()
    const quote = text[start] === "'" ? "'" : '"'
    if (text[start] === quote && (end === start + 1 || text[end - 1] !== quote)) return false
    // Don't consume a following assignment or leave a stray quote behind.
    if (!/^(?:$|[\t\n\f\r ]|\/?>)/.test(text.slice(end))) return false
    if (/["'=]/.test(afterWhitespace(text, end))) return false
    return {start, end, quote}
}

const maxBytes = 2 * 1024 * 1024
const voidTags = new Set("area base br col embed hr img input link meta param source track wbr".split(" "))

// Mismatched closing tags walk the parser's entire parent chain. Formatting
// also caches indentation strings and materializes all lines before joining.
function withinStructureBudget(text) {
    // Match the parser's synthetic closing brackets for incomplete tags.
    const scanner = service.createScanner(text, 0, undefined, true)
    const stack = []
    let work = text.length
    let startTag, endTag
    for (let token = scanner.scan(); token !== TokenType.EOS; token = scanner.scan()) {
        if (token === TokenType.StartTagOpen) {
            startTag = undefined
        } else if (token === TokenType.StartTag) {
            startTag = scanner.getTokenText().toLowerCase()
        } else if (token === TokenType.StartTagClose) {
            if (scanner.getTokenLength() && !voidTags.has(startTag)) stack.push(startTag)
        } else if (token === TokenType.EndTagOpen) {
            endTag = undefined
        } else if (token === TokenType.EndTag) {
            endTag = scanner.getTokenText().toLowerCase()
        } else if (token === TokenType.EndTagClose) {
            const index = stack.lastIndexOf(endTag)
            if (index >= 0) stack.length = index
        }
        work += 2 * stack.length + 1
        if (stack.length > 128 || work > 4 * maxBytes) return false
    }
    return true
}

function fits(text, limit) {
    if (text.length > limit) return false
    for (const character of text) {
        const code = character.codePointAt(0)
        limit -= code < 128 ? 1 : code < 2048 ? 2 : code < 65536 ? 3 : 4
        if (limit < 0) return false
    }
    return true
}

const diagnostics = new Map(Object.entries({
    "eof-in-tag": "Balise incomplète en fin de fichier",
    "eof-before-tag-name": "Nom de balise manquant après « < »",
    "missing-end-tag-name": "Nom manquant après « </ »",
    "invalid-first-character-of-tag-name": "Le nom de balise commence par un caractère invalide",
    "end-tag-with-attributes": "Supprimez les attributs de la balise fermante",
    "end-tag-without-matching-open-element": "Balise fermante sans balise ouvrante",
    "closing-of-element-with-open-child-elements": "Fermez d’abord les balises imbriquées",
    "end-tag-with-trailing-solidus": "Supprimez le « / » final de la balise fermante",
    "unexpected-solidus-in-tag": "« / » inattendu dans la balise",
    "non-void-html-element-start-tag-with-trailing-solidus": "Utilisez une balise fermante au lieu de « /> »",
    "unexpected-question-mark-instead-of-tag-name": "Nom de balise attendu à la place de « ? »",
    "duplicate-attribute": "Attribut en double",
    "missing-attribute-value": "Valeur d’attribut manquante",
    "missing-whitespace-between-attributes": "Séparez les attributs par une espace",
    "unexpected-equals-sign-before-attribute-name": "« = » inattendu avant le nom de l’attribut",
    "unexpected-character-in-attribute-name": "Caractère invalide dans le nom de l’attribut",
    "unexpected-character-in-unquoted-attribute-value": "Entourez la valeur de l’attribut de guillemets",
    "unknown-named-character-reference": "Entité HTML inconnue",
    "missing-semicolon-after-character-reference": "Terminez l’entité HTML par « ; »",
    "eof-in-comment": "Commentaire non fermé en fin de fichier",
    "nested-comment": "Commentaire imbriqué",
    "incorrectly-opened-comment": "Commencez le commentaire par « <!-- »",
    "incorrectly-closed-comment": "Terminez le commentaire par « --> »",
}))

function diagnostic(code) {
    if (diagnostics.has(code)) return diagnostics.get(code)
    if (code.includes("doctype")) return "Déclaration DOCTYPE incorrecte"
    if (code.includes("character")) return "Caractère HTML invalide"
    if (code.startsWith("eof-")) return "Élément incomplet en fin de fichier"
    return "Vérifiez la syntaxe HTML à cet endroit"
}

const literalTags = new Set([
    "title", "textarea",
    ...Object.values(htmlSyntax.TAG_NAMES).filter(tag => htmlSyntax.hasUnescapedText(tag, true)),
])
// HTML token comparisons cannot detect changes inside scripts or styles,
// such as a removed descendant combinator in a CSS selector.
const protectedTags = new Set(["pre", ...literalTags])

// Until the delimiter is typed, parse5 treats a partial closing tag as
// literal text. Complete it directly so indentation remains part of the body.
function literalClosingTag(text, cursor, tag, {startTag, endTag}) {
    if (tag === "plaintext") return
    const opening = text.lastIndexOf("<", cursor - 1)
    if (opening < startTag.endOffset || text[opening + 1] !== "/" || cursor < opening + 2) return
    if (endTag && opening !== endTag.startOffset) return
    const name = text.slice(opening + 2).match(/^[a-zA-Z]*/)[0]
    const end = opening + 2 + name.length
    if (cursor > end || !tag.startsWith(name.toLowerCase())) return
    const next = afterWhitespace(text, end)
    if (next && next !== ">" && next !== "<") return

    // Inside double-escaped script data even a complete </script> can be text.
    if (tag === "script" && !endTag) {
        const body = text.slice(startTag.endOffset, opening)
        if (body.includes("<!--")) {
            const probe = parseFragment("<script>" + body + "</script>", {sourceCodeLocationInfo: true})
            if (!probe.childNodes[0].sourceCodeLocation.endTag) return
        }
    }
    const label = "/" + text.slice(startTag.startOffset + 1, startTag.startOffset + 1 + tag.length)
    return completion(label, opening + 1, end, next === ">" ? label : label + ">")
}

// Literal tags can also close an ancestor or hide later markup from the
// language service. Mask them before its parse, keeping UTF-16 offsets intact.
function maskLiteralContent(text, {cursor, onParseError}) {
    const nodes = [parseFragment(text, {sourceCodeLocationInfo: true, onParseError})]
    let masked, closing
    while (nodes.length) {
        const node = nodes.pop()
        const tag = node.tagName
        if (node.namespaceURI === htmlSyntax.NS.HTML && literalTags.has(tag)) {
            const location = node.sourceCodeLocation
            const start = location.startTag.endOffset
            const end = location.endTag?.startOffset ?? text.length
            if (cursor >= start && cursor <= (location.endTag?.endOffset ?? end)) {
                closing = literalClosingTag(text, cursor, tag, location)
            }
            if (text.slice(start, end).includes("<")) {
                masked ??= text.split("")
                for (let index = start; index < end; index++) {
                    if (text[index] !== "\n" && text[index] !== "\r") masked[index] = " "
                }
            }
        } else {
            for (const child of node.content?.childNodes ?? node.childNodes ?? []) nodes.push(child)
        }
    }
    return {masked: masked ? masked.join("") : text, closing}
}

// Compare tokens before tree construction can merge or discard tags. For
// example, a slash next to an unquoted value belongs to the value in HTML.
class FormatParser extends Parser {
    markup = []
    bodies = []
    depth = 0

    constructor(text) {
        super({sourceCodeLocationInfo: true})
        this.tokenizer.write(text, true)
        if (this.depth) this.bodies.at(-1).end = text.length
    }

    onStartTag(token) {
        this.markup.push(token.tagName, token.selfClosing, token.attrs.length)
        for (const {name, value} of token.attrs) this.markup.push(name, value)
        super.onStartTag(token)
        // A pre can contain other protected elements. Copy only the outer
        // span so each character is restored at most once.
        if (token.selfClosing && token.ackSelfClosing) return
        if (this.depth) {
            if (token.tagName === this.bodies.at(-1).tag) this.depth++
        } else if (protectedTags.has(token.tagName)) {
            this.bodies.push({tag: token.tagName, start: token.location.endOffset})
            this.depth = 1
        }
    }

    onEndTag(token) {
        this.markup.push("/" + token.tagName)
        if (this.depth && token.tagName === this.bodies.at(-1).tag) {
            this.depth--
            if (!this.depth) this.bodies.at(-1).end = token.location.startOffset
        }
        super.onEndTag(token)
    }
}

function formatSpans(text) {
    const {markup, bodies} = new FormatParser(text)
    return {markup, bodies}
}

function preserveContent(text, formatted) {
    const before = formatSpans(text)
    const after = formatSpans(formatted)
    if (before.markup.length !== after.markup.length || before.bodies.length !== after.bodies.length ||
        before.markup.some((value, index) => value !== after.markup[index])) {
        return {error: "Le formatage modifierait les balises ou leurs attributs. Vérifiez les guillemets."}
    }
    if (!before.bodies.length) return {formatted}
    // Even with contentUnformatted, the printer consumes leading whitespace
    // before reading raw content. In textarea a newly exposed LF is ignored.
    const parts = []
    let offset = 0
    for (const [index, body] of before.bodies.entries()) {
        const replacement = after.bodies[index]
        parts.push(formatted.slice(offset, replacement.start), text.slice(body.start, body.end))
        offset = replacement.end
    }
    parts.push(formatted.slice(offset))
    if (parts.reduce((size, part) => size + part.length, 0) > maxBytes) return {error: "Résultat supérieur à 2 Mio"}
    const result = parts.join("")
    return fits(result, maxBytes) ? {formatted: result} : {error: "Résultat supérieur à 2 Mio"}
}

function run({op,text,cursor}){
    if (!withinStructureBudget(text)) {
        return {error: op === "format" ? "Document trop complexe à formater" : "Document trop complexe à analyser"}
    }
    // The formatter trims all ECMAScript whitespace, including BOM and NBSP.
    const leading = op === "format" ? text.match(/^\s*/)[0] : ""
    const preserved = /[^\t\n\f\r ]/.test(leading) ? leading : ""
    const doc = TextDocument.create("file:///index.html", "html", 1, text.slice(preserved.length))
    if (op === "format") {
        try {
            const formatted = preserved + TextDocument.applyEdits(doc,service.format(doc,undefined,{
                tabSize:2,insertSpaces:true,wrapLineLength:100,indentInnerHtml:true,
                contentUnformatted: [...protectedTags].join(",")
            }))
            if (!fits(formatted, maxBytes)) return {error: "Résultat supérieur à 2 Mio"}
            return preserveContent(text, formatted)
        } catch (error) {
            if (error instanceof RangeError) return {error: error.message}
            throw error
        }
    }
    const issues = []
    function report(offset, label, code) {
        if (issues.length >= 40) return
        const line = doc.positionAt(offset).line + 1
        issues.push({start:offset,end:offset,code,label:"L"+line+" · "+label})
    }
    const {masked, closing} = maskLiteralContent(text, op === "check" ? {
        onParseError(error) {
            report(error.startOffset, diagnostic(error.code), error.code)
        },
    } : {cursor})
    if (masked !== text && !withinStructureBudget(masked)) {
        return {error: "Document trop complexe à analyser"}
    }
    if (closing) return {items: [closing]}
    const markup = masked === text ? doc : TextDocument.create(doc.uri, doc.languageId, doc.version, masked)
    const html = service.parseHTMLDocument(markup)
    if(op==="check"){
        const nodes = [...html.roots]
        while(nodes.length && issues.length<40){
            const node=nodes.pop()
            if(!node.closed && node.tag && !optional.has(node.tag.toLowerCase())){
                report(node.start,"<"+node.tag+"> non fermée")
            }
            for(const child of node.children)nodes.push(child)
        }
        return {items:issues.sort((a,b)=>a.start-b.start)}
    }
    const position = markup.positionAt(cursor)
    const items=[]
    // After </ only doComplete supplies a replacement range for the tag name.
    if (text[cursor - 1] === ">") {
        // Both completion APIs can propose an insertion after an opening tag.
        const node = html.findNodeBefore(cursor)
        if (node.startTagEnd === cursor && node.endTagStart !== undefined) return {items}
        const close = service.doTagComplete(markup, position, html)
        if (close?.startsWith("$0</")) items.push(completion(close.slice(2), cursor, cursor, close))
    }
    // Rejected candidates don't count toward the result limit. Thousands of
    // data attributes can share one long replacement prefix.
    const prefixes = new Map()
    let existingAttributes, afterName, value, entitySuffix
    let remaining = maxBytes
    for(const entry of service.doComplete(markup,position,html).items){
        if(items.some(item=>item.label===entry.label))continue
        const edit=entry.textEdit
        if(!edit || !edit.range)continue
        let start = markup.offsetAt(edit.range.start)
        // Attribute values include any quotes to insert in filterText.
        const candidate = entry.kind === CompletionItemKind.Unit ? entry.label : entry.filterText ?? entry.label
        let typed = prefixes.get(start)
        remaining -= candidate.length + 1
        if (typed === undefined) remaining -= cursor - start
        if (remaining < 0) return {error: "Document trop complexe à analyser"}
        if (typed === undefined) {
            typed = prefix(text.slice(start, cursor))
            prefixes.set(start, typed)
        }
        if (!prefix(candidate).startsWith(typed)) continue
        let end = markup.offsetAt(edit.range.end)
        if (entry.label.startsWith("/")) {
            // The service's reindent edit ends at the cursor even inside a name.
            if (end === cursor) end += text.slice(cursor).match(/^[\w:.-]*/)[0].length
            // A separated name could be unrelated text. Don't insert a second tag before it.
            if (/^\s+[\w:.-]/.test(text.slice(end))) continue
        }
        let snippet = edit.newText
        const attribute = entry.kind === CompletionItemKind.Value || entry.kind === CompletionItemKind.Function
        if (attribute) {
            existingAttributes ??= otherAttributes(masked, html.findNodeBefore(cursor).start, start, end)
            if (existingAttributes.has(attributeName(entry.label))) continue
            // Learned data attributes always include a value placeholder.
            afterName ??= afterWhitespace(text, end)
            if (afterName === '"' || afterName === "'") continue
            if (afterName === "=") snippet = entry.label
        } else if (entry.kind === CompletionItemKind.Unit && snippet.startsWith('"')) {
            value ??= attributeValue(text, start)
            if (!value) continue
            start = value.start
            end = value.end
            snippet = value.quote + entry.label + value.quote
        } else if (entry.kind === CompletionItemKind.Keyword && entry.label.startsWith("&")) {
            entitySuffix ??= text.slice(end).match(/^[A-Za-z0-9]*;?/)[0]
            if (entitySuffix && !entitySuffix.endsWith(";")) continue
            end += entitySuffix.length
        } else if (entry.label === "!DOCTYPE") {
            const next = afterWhitespace(text, end)
            if (next === ">") snippet = snippet.slice(0, -1)
            else if (next && next !== "<") continue
        }
        const item = completion(entry.label, start, end, snippet)
        // At the end of whitespace the service inserts before the next attribute.
        // Keep the separator outside the snippet so the caret stays in place.
        if (attribute && start === end && /[^\t\n\f\r "'<>/=]/.test(text.charAt(end))) {
            item.insert += " "
        }
        items.push(item)
        if(items.length>=48)break
    }
    return {items}
}
globalThis.htmlRequest = input => {
    const result = JSON.stringify(run(JSON.parse(input)))
    return fits(result, 2 * maxBytes) ? result : JSON.stringify({error: "Réponse HTML trop volumineuse"})
}
