import {build} from "esbuild"
await build({entryPoints:["service.js"],bundle:true,format:"iife",platform:"browser",target:"safari17",minify:true,legalComments:"inline",outfile:process.argv[2]})
