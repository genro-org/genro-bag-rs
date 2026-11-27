import json
from genro_bag import Bag

bag = Bag()
events = []
def observe(**event):
    events.append([event["evt"], event.get("pathlist"), event["node"].label,
                   event.get("reason"), bool(event.get("fired"))])

bag.subscribe("log", any=observe)
bag.set_item("order.quantity", 1, _reason="input")
bag.set_item("order.quantity", 2, _reason="input")
bag.set_item("order.quantity", 2, _reason="input")
bag.set_item("order.quantity", 2, {"unit":"each"}, _reason="server")
bag.set_item("order.signal", "click", _fired=True)
bag.pop_node("order.quantity", _reason="client")
print(json.dumps(events))
