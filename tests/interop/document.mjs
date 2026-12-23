import {Bag} from '@genrojs/bag';
import {readFileSync} from 'node:fs';
import assert from 'node:assert/strict';
const load = path=>Bag.fromXml(readFileSync(path,'utf8'));
const py=load('python.xml'), rust=load('rust.xml');
assert.deepEqual(rust.keys(),py.keys());
assert.equal(rust.toXml(),py.toXml());
console.log('PASS JS reads equivalent Python and Rust XML fragments');
