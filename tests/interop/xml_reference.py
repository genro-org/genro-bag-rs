import json
from genro_bag import Bag

text = '<root><item n="1">A</item><item_1>B</item_1><item>C</item></root>'
document = Bag.from_xml(text)
branch = document['root']
print(json.dumps({'keys': list(document.keys()), 'labels': list(branch.keys()), 'fragment': branch.to_xml()}))
