// JS consumes Python -> Rust and sends the modified Bag back through Rust.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {createRequire} from 'node:module';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
const [jsRoot, transport, compact] = process.argv.slice(2);
const {Bag} = await import(pathToFileURL(path.join(jsRoot, 'src', 'index.js')));
const input = fs.readFileSync(0);
if (transport === 'records') {
    const bag = Bag.fromTytx(input);
    const encoded = bag.toJson();
    assert.equal(Bag.fromJson(encoded).getItem('r_00.label'),bag.keys()[0]);
    process.stdout.write(encoded);
    process.exit(0);
}
if (transport.startsWith('class-')) {
    const get = createRequire(path.resolve(jsRoot,'package.json'));
    const {getSubtypeDict,setSubtypeDict} = await import(pathToFileURL(get.resolve('@genrojs/tytx')));
    class Source extends Bag {}
    setSubtypeDict('X', {...getSubtypeDict('X'), Source});
    const format=transport.slice('class-'.length);
    const bag=Bag.fromTytx(input,format);
    assert.equal(bag.constructor,Source);
    assert.equal(bag.getItem('same').constructor,Source);
    assert.equal(bag.getItem('plain').constructor,Bag);
    assert.equal(bag.getItem('values')[0].constructor,Source);
    bag.setItem('plain.from_js',71);
    process.stdout.write(bag.toTytx(format, compact === 'true'));
    process.exit(0);
}
if (transport === 'duplicates') {
    const bag = Bag.fromTytx(input);
    assert.deepEqual(bag.keys(), ['dup', 'between', 'dup']);
    process.stdout.write(bag.toTytx());
    process.exit(0);
}
const bag = Bag.fromTytx(input, transport);
assert.equal(bag.getItem('order.quantity'), 3);
assert.equal(bag.getItem('order.note'), '37.50::N');
assert.equal(bag.getItem('order.total').toString(), '37.5');
assert.equal(bag.getNode('order.quantity').nodeTag, 'line');
assert.equal(bag.getItem('rust'), 'from Rust::T');
assert(bag.getItem('empty') instanceof Bag);
bag.setItem('javascript', 'from JS::T');
process.stdout.write(bag.toTytx(transport, compact === 'true'));
