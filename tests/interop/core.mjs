import path from 'node:path';
import {pathToFileURL} from 'node:url';
const {Bag}=await import(pathToFileURL(path.join(process.argv[2],'src/index.js')));
const b=new Bag();
b.setItem('rows.a.count', 2);
b.setItem('rows.b.count', 4);
b.setItem('rows.a?id', 1);
b.setItem('rows.b?id', '1');
b.setItem('rows.a?unit&caption', ['kg','first']);
b.setItem('rows.a?caption', null);
b.setItem('title','',null,'<');
const removed=b.pop('rows.b.count');
console.log(JSON.stringify([b.keys(), b.getItem('rows.#id=1.count'), b.getItem('rows.#1?id'),
    b.getItem('rows.a?unit&id'), b.query('rows:#k'), b.getLeaves(), removed]));
