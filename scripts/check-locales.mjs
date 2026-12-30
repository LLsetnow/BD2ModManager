import { readFileSync, readdirSync } from 'node:fs'
import { baseCompile } from '@intlify/message-compiler'
import { deepStrictEqual } from 'node:assert'

const directory = new URL('../src/locales/', import.meta.url)

// Use Vue's own grammar, including literal escapes such as {'@'}.
// Compare both directions so keys missing from the source locale are caught too.
function signatures(file) {
    const result = new Map()
    function visit(value, path) {
        if (typeof value === 'string') {
            try {
                const { ast } = baseCompile(value, { jit: true, optimize: false })
                const args = new Set()
                for (const message of ast.body.cases ?? [ast.body]) {
                    for (const item of message.items) {
                        if (typeof item.key === 'string') args.add(item.key)
                        if (typeof item.index === 'number') args.add(String(item.index))
                    }
                }
                result.set(path, [...args].sort())
            } catch (cause) {
                throw new Error(file + ' / ' + path, { cause })
            }
        } else {
            for (const [key, child] of Object.entries(value)) visit(child, path ? path + '.' + key : key)
        }
    }
    visit(JSON.parse(readFileSync(new URL(file, directory), 'utf8')), '')
    return result
}

const source = signatures('en-US.json')
for (const file of readdirSync(directory).filter(name => name.endsWith('.json'))) {
    const actual = signatures(file)
    for (const key of new Set([...source.keys(), ...actual.keys()])) {
        deepStrictEqual(actual.get(key), source.get(key), file + ' / ' + key)
    }
    console.log(file, actual.size, 'messages checked')
}
