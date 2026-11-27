"""Compare a path/attribute/query trace against the installed reference Bag."""
import json
from genro_bag import Bag

b = Bag()
b.set_item('rows.a.count', 2)
b.set_item('rows.b.count', 4)
b.set_item('rows.a?id', 1)
b.set_item('rows.b?id', '1')
b.set_item('rows.a?unit&caption', ('kg', 'first'))
b.set_item('rows.a?caption', None)
b.set_item('title', '', node_position='<')
removed = b.pop('rows.b.count')
print(json.dumps([
    list(b.keys()), b.get_item('rows.#id=1.count'), b.get_item('rows.#1?id'),
    list(b.get_item('rows.a?unit&id')), list(b.query('rows:#k')),
    list(b.get_leaves()), removed,
]))
