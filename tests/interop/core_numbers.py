"""Measure Python's default decimal context, big integers, missing values and sort order."""
import json
from decimal import Decimal
from genro_bag import Bag

def total(items):
    b = Bag()
    for i, value in enumerate(items):
        b.set_item(f"v{i}", value)
    return str(b.sum("#v", True))
data = Bag({"first": None, "max": 9007199254740993, "second": None, "float": 9007199254740992.0})
data.sort("#v:a")
asc = list(data.keys())
data.sort("#v:D")
print(json.dumps([
    total([Decimal("0.10"), Decimal("0.20")]),
    total([Decimal("9999999999999999999999999999.9"), Decimal("0.30")]),
    total([10**50, 1]), total([None, 4]), asc, list(data.keys()),
]))
