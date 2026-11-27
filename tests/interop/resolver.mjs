import path from 'node:path';
import {pathToFileURL} from 'node:url';
const {Bag, BagResolver, BagCbResolver, UuidResolver} = await import(pathToFileURL(path.join(process.argv[2], 'src/index.js')));
function run(readOnly) {
    const bag = new Bag(), calls = [];
    const resolver = new BagCbResolver({
        callback: ({n}) => { calls.push(n); return n; }, n: 1, cacheTime: -1, readOnly
    });
    bag.setItem('value', resolver);
    const result = [bag.getItem('value')];
    bag.setAttr('value', {ui: true});
    result.push(bag.getItem('value'));
    bag.setAttr('value', {n: 2});
    result.push(bag.getItem('value'), bag.getItem('value?n=8::L'), bag.getItem('value'), bag.getItem('value', null, true));
    resolver.reset();
    result.push(bag.getItem('value'));
    return [result, calls];
}
if (process.argv[3] === 'uuid') {
    function check(version) {
        const r = new UuidResolver({version}), first = r.resolve(), second = r.resolve();
        r.reset();
        return [+first[14],first === second,r.resolve() !== first];
    }
    console.log(JSON.stringify([check('uuid4'),check('uuid1')]));
} else if (process.argv[3] === 'base') {
    class Loader extends BagResolver { load() { return 42; } }
    const bag = new Bag();
    bag.setItem('value', new Loader());
    console.log(JSON.stringify([bag.getItem('value'), bag.getItem('value',null,true)]));
} else {
    console.log(JSON.stringify([run(false), run(true)]));
}
