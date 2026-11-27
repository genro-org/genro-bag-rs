"""Report the same passive callback resolver observations as Rust and JS."""
import json
from genro_bag import Bag, BagResolver
import sys
from genro_bag.resolver import BagCbResolver

def run(read_only):
    bag = Bag()
    calls = []
    def load(n):
        calls.append(n)
        return n
    resolver = BagCbResolver(load, cache_time=-1, read_only=read_only, n=1)
    bag.set_item("value", resolver)
    read = bag.get_item
    result = [read("value")]
    bag.set_attr("value", ui=True)
    result.append(read("value"))
    bag.set_attr("value", n=2)
    result.extend([read("value"), read("value?n=8::L"), read("value"), read("value", static=True)])
    resolver.reset()
    result.append(read("value"))
    return [result, calls]

if sys.argv[1:] == ["uuid"]:
    from uuid import UUID
    from genro_bag.resolvers import UuidResolver
    def check(version):
        resolver = UuidResolver(version)
        first = resolver()
        second = resolver()
        resolver.reset()
        third = resolver()
        return [UUID(first).version, first == second, third != first]
    print(json.dumps([check("uuid4"),check("uuid1")]))
elif sys.argv[1:] == ["base"]:
    class Loader(BagResolver):
        def load(self):
            return 42
    bag = Bag()
    bag.set_item("value", Loader())
    print(json.dumps([bag.get_item("value"), bag.get_item("value", static=True)]))
else:
    print(json.dumps([run(False), run(True)]))
