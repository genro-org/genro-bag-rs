"""Run the label lookup cases on the reference Bag and read the documents of Rust.

Argument: the fixture path. Standard input: the final TYTX document of each case, from Rust.
"""
import json
import sys
from genro_bag import Bag


def plain(value):
    return None if isinstance(value, Bag) else value


def event_row(event):
    evt = event["evt"]
    diff = event.get("attrs_diff")
    return [
        evt, event.get("pathlist"), event["node"].label, event.get("ind"), event.get("reason"),
        plain(event.get("oldvalue")) if evt.startswith("upd_value") else None,
        plain(event["node"].static_value),
        {name: [change["old"], change["new"]] for name, change in diff.items()} if diff else None,
    ]


def step(bag, op, *args):
    """Return the Bag to use for the next step, and the result of this one."""
    if op == "set":
        path, value, position = (*args, ">")[:3]
        try:
            bag.set_item(path, value, node_position=position)
        except Exception:
            return bag, "error"
        return bag, "ok"
    if op == "fill":
        for i in range(args[1]):
            bag.set_item(f"{args[0]}{i:03}", i)
        return bag, "ok"
    if op == "replace":
        return bag.fill_from(args[0]), "ok"
    if op == "rename":
        bag.get_node(args[0], static=True).label = args[1]
        return bag, "ok"
    if op == "copy":
        return bag.deepcopy(), "ok"
    if op == "wire":
        return Bag.from_tytx(bag.to_tytx()), "ok"
    if op == "get":
        return bag, bag.get_item(args[0], static=True)
    if op == "node":
        node = bag.get_node(args[0], static=True)
        return bag, None if node is None else node.label
    if op == "has":
        return bag, args[0] in bag
    if op == "pop":
        return bag, bag.pop(args[0])
    if op == "keys":
        return bag, list((bag.get_item(args[0], static=True) if args[0] else bag).keys())
    raise ValueError(op)


def run(case):
    bag = Bag()
    bag.fill_from(case.get("start", {}))
    events = []
    if "events" in case:
        bag.subscribe("log", any=lambda **event: events.append(event_row(event)))
    results = []
    for (op, *_) in case["steps"]:
        bag, result = step(bag, *op)
        results.append(result)
    return bag, results, events


def main():
    with open(sys.argv[1], encoding="utf-8") as fixture:
        cases = json.load(fixture)
    documents = json.load(sys.stdin)
    output = {}
    for case in cases:
        bag, results, events = run(case)
        output[case["name"]] = {
            "results": results, "events": events, "document": bag.to_tytx(),
            "reread": Bag.from_tytx(documents[case["name"]]).to_tytx(),
        }
    print(json.dumps(output))


if __name__ == "__main__":
    main()
