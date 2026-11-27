import {join} from 'node:path';
import {pathToFileURL} from 'node:url';

const {Bag} = await import(pathToFileURL(join(process.env.GENRO_BAG_JS, 'src/index.js')));
const text = '<root><item n="1">A</item><item_1>B</item_1><item>C</item></root>';
const branch = Bag.fromXml(text);
console.log(JSON.stringify({keys:branch.keys(),labels:branch.keys(),fragment:branch.toXml()}));
