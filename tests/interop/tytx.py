"""Python producer and consumer for the Rust interop integration test."""
import sys
from datetime import date
from decimal import Decimal
from genro_bag import Bag

action, transport, compact = sys.argv[1:]
if action == 'records':
    bag = Bag.from_tytx(sys.stdin.buffer.read())
    encoded = bag.to_json(typed=transport != 'untyped')
    # This is ingestion into generic row data, as guaranteed by from_json.
    assert Bag.from_json(encoded).get_item('r_00.label') == bag.keys()[0]
    sys.stdout.buffer.write(encoded.encode())
    sys.exit(0)
if action in ('produce-class', 'check-class'):
    from genro_tytx import get_subtype_dict, set_subtype_dict
    class Source(Bag):
        pass
    set_subtype_dict('X', {**get_subtype_dict('X'), 'Source': Source})
    if action == 'produce-class':
        bag = Source()
        bag.set_item('same', Source())
        bag.set_item('plain', Bag())
        bag.set_item('values', [Source({'x': 3})])
        out = bag.to_tytx(transport, compact=compact == 'true')
        sys.stdout.buffer.write(out.encode() if isinstance(out, str) else out)
    else:
        bag = Bag.from_tytx(sys.stdin.buffer.read(), transport=transport)
        assert type(bag) is Source and type(bag['same']) is Source
        assert type(bag['plain']) is Bag and type(bag['values'][0]) is Source
        assert bag['plain.from_js'] == 71
    sys.exit(0)
if action == 'duplicates':
    bag = Bag.from_tytx(sys.stdin.buffer.read(), transport='json')
    assert bag.keys() == ['dup', 'between']
    assert bag['dup'] == 'last'
    sys.stdout.buffer.write(bag.to_tytx().encode())
    sys.exit(0)
if action == 'produce':
    bag = Bag()
    bag.set_item('order.quantity', 3, node_tag='line')
    bag.set_item('order.total', Decimal('37.50'), day=date(2025, 6, 1))
    bag.set_item('order.note', '37.50::N')
    bag.set_item('order.null', None)
    bag.set_item('basket', [Decimal('1.25'), {'stamp': date(2024, 2, 29), 'literal': '::X'}])
    bag.set_item('bytes', b'\x00\x11\xff')
    bag.set_item('empty', Bag())
    bag.set_item('compound', [Bag({'inner': 1}), {'bag': Bag({'other': 'v'})}])
else:
    wire = sys.stdin.buffer.read()
    bag = Bag.from_tytx(wire, transport=transport)
    assert bag['order.total'] == Decimal('37.50')
    assert bag.get_node('order.total').attr['day'] == date(2025, 6, 1)
    assert bag.get_node('order.quantity').node_tag == 'line'
    assert bag['order.note'] == '37.50::N'
    assert bag['basket'] == [Decimal('1.25'), {'stamp': date(2024, 2, 29), 'literal': '::X'}]
    assert bag['bytes'] == b'\x00\x11\xff'
    assert bag['compound'][0]['inner'] == 1
    assert bag['compound'][1]['bag']['other'] == 'v'
    assert isinstance(bag['empty'], Bag)
    assert bag['javascript'] == 'from JS::T'
    assert bag['rust'] == 'from Rust::T'
    sys.exit(0)
encoded = bag.to_tytx(transport, compact=compact == 'true')
sys.stdout.buffer.write(encoded.encode() if isinstance(encoded, str) else encoded)
