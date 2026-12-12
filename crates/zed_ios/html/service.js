import {getLanguageService} from 'vscode-html-languageservice'
import {TextDocument} from 'vscode-languageserver-textdocument'
import {parseFragment} from 'parse5'

const service=getLanguageService()
const optional=new Set("html head body p li dt dd rt rp optgroup option colgroup thead tbody tfoot tr td th".split(" "))

function completion(label, start, end, snippet) {
    const value = snippet.replace(/\$\{\d+:([^}]*)\}/g, "$1")
    const marker = value.search(/\$\d+/)
    const insert = value.replace(/\$\d+/g, "")
    return {label, start, end, insert, caret: marker < 0 ? insert.length : marker}
}

function prefix(value) {
    return value.replace(/^\s*<?\/?/, "").toLowerCase()
}

function run({op,text,cursor}){
    const doc=TextDocument.create("file:///index.html","html",1,text)
    const position=doc.positionAt(cursor)
    const html=service.parseHTMLDocument(doc)
    if(op==="format"){
        return {formatted:TextDocument.applyEdits(doc,service.format(doc,undefined,{
            tabSize:2,insertSpaces:true,wrapLineLength:100,indentInnerHtml:true
        }))}
    }
    if(op==="check"){
        const issues=[]
        function report(offset,label){
            if(issues.length>=40)return
            const line=doc.positionAt(offset).line+1
            issues.push({start:offset,end:offset,label:"L"+line+" · "+label})
        }
        parseFragment(text,{onParseError:e=>report(e.startOffset,e.code)})
        const nodes=[...html.roots]
        while(nodes.length && issues.length<40){
            const node=nodes.pop()
            if(!node.closed && node.tag && !optional.has(node.tag.toLowerCase())){
                report(node.start,"<"+node.tag+"> non fermée")
            }
            for(const child of node.children)nodes.push(child)
        }
        return {items:issues.sort((a,b)=>a.start-b.start)}
    }
    const items=[]
    const close=service.doTagComplete(doc,position,html)
    if(close)items.push(completion(close.replace('$0',''), cursor, cursor, close))
    for(const entry of service.doComplete(doc,position,html).items){
        if(items.some(item=>item.label===entry.label))continue
        const edit=entry.textEdit
        if(!edit || !edit.range)continue
        const start=doc.offsetAt(edit.range.start), end=doc.offsetAt(edit.range.end)
        if (!prefix(entry.filterText ?? entry.label).startsWith(prefix(text.slice(start, cursor)))) continue
        items.push(completion(entry.label, start, end, edit.newText))
        if(items.length>=48)break
    }
    return {items}
}
globalThis.htmlRequest=input=>JSON.stringify(run(JSON.parse(input)))
