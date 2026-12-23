"""Round trip Python legacy documents through the Rust public API."""
import datetime
import decimal
import subprocess
from pathlib import Path
from genro_bag import Bag

source=Bag(dict(title='Æ & b',date=datetime.date(2026,12,23),n=0,b=False,v=None,
                amount=decimal.Decimal('12.50'),nested=Bag(dict(a='b')),empty=Bag(),
                clock=datetime.time(23,1),ratio=1.5,blank='',literal='a::L'))
source.set_item('not-key','text',_attributes=dict(n=3,l=False))
xml=source.to_xml(legacy_mode=True)
Path('python.xml').write_text(xml)
result=subprocess.check_output(['target/debug/examples/legacy_xml'],input=xml,text=True)
Path('rust.xml').write_text(result)
decoded=Bag.from_xml(result,legacy_mode=True,raise_on_error=True)
for node in source.get_nodes():
    v=decoded[node.label]
    assert type(v) is type(node.value),(node.label,v,type(v))
    if isinstance(v,Bag):
        assert len(v)==len(node.value)
    else:
        assert v==node.value,(node.label,v,node.value)
assert decoded['nested.a']=='b'
assert str(decoded['amount'])=='12.50'
assert decoded.get_node('not-key').attr==source.get_node('not-key').attr
print('PASS Python -> Rust -> Python values and types')
