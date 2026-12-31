// Run the label lookup cases on the JavaScript Bag and read the documents of Rust.
// Argument: the fixture path. Standard input: the final TYTX document of each case, from Rust.
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';
const {Bag} = await import(pathToFileURL(join(process.env.GENRO_BAG_JS, 'src/index.js')));

const plain = value => value instanceof Bag ? null : value ?? null;
function eventRow({evt, pathlist, node, ind, reason, oldvalue, attrs_diff: diff}) {
    return [
        evt, pathlist, node.label, ind ?? null, reason ?? null,
        evt.startsWith('upd_value') ? plain(oldvalue) : null,
        plain(node.getValue(true)),
        diff ? Object.fromEntries(Object.entries(diff).map(([k, v]) => [k, [v.old, v.new]])) : null,
    ];
}
// Return the Bag to use for the next step, and the result of this one.
function step(bag, op, ...args) {
    switch (op) {
    case 'set':
        try {
            bag.setItem(args[0], args[1], null, args[2] ?? '>');
        } catch {
            return [bag, 'error'];
        }
        return [bag, 'ok'];
    case 'fill':
        for (let i = 0; i < args[1]; i++) bag.setItem(args[0] + String(i).padStart(3, '0'), i);
        return [bag, 'ok'];
    case 'replace':
        bag.fillFrom(args[0]);
        return [bag, 'ok'];
    case 'rename':
        bag.getNode(args[0]).label = args[1];
        return [bag, 'ok'];
    case 'copy':
        return [bag.deepcopy(), 'ok'];
    case 'wire':
        return [Bag.fromTytx(bag.toTytx()), 'ok'];
    case 'get':
        return [bag, bag.getItem(args[0], null, true)];
    case 'node':
        return [bag, bag.getNode(args[0])?.label ?? null];
    case 'has':
        return [bag, bag.has(args[0])];
    case 'pop':
        return [bag, bag.pop(args[0])];
    case 'keys':
        return [bag, (args[0] ? bag.getItem(args[0], null, true) : bag).keys()];
    default:
        throw new Error(op);
    }
}

const cases = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const documents = JSON.parse(readFileSync(0, 'utf8'));
const output = {};
for (const {name, start, steps, events: observed} of cases) {
    let bag = new Bag();
    bag.fillFrom(start ?? {});
    const results = [], events = [];
    if (observed) bag.subscribe('log', {any: event => events.push(eventRow(event))});
    for (const [op] of steps) {
        let result;
        [bag, result] = step(bag, ...op);
        results.push(result);
    }
    output[name] = {
        results, events, document: bag.toTytx(),
        reread: Bag.fromTytx(documents[name]).toTytx(),
    };
}
console.log(JSON.stringify(output));
