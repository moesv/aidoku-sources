"""Run a release WASM against captured HTML in Aidoku's Wasm3 fork.
Usage: python wasm_replay.py libwasm3.so reader.wasm chapter.html chapterlog.js
Host imports for this chapter only. This is not an iOS UI test.
"""
import ctypes as C
import inspect
import sys
from pathlib import Path
from bs4 import BeautifulSoup, Tag, NavigableString

lib = C.CDLL(sys.argv[1]); ptr = C.c_void_p; u32 = C.c_uint32; msg = C.c_char_p

def fn(name, result, *args):
    f = getattr(lib, 'm3_' + name); f.restype = result; f.argtypes = args; return f

def check(error):
    if error: raise RuntimeError(error.decode())

wasm = Path(sys.argv[2]).read_bytes(); chapter = Path(sys.argv[3]).read_bytes(); script = Path(sys.argv[4]).read_bytes()
env = fn('NewEnvironment', ptr)(); runtime = fn('NewRuntime', ptr, ptr, u32, ptr)(env, 204800, None); module = ptr()
check(fn('ParseModule', msg, ptr, C.POINTER(ptr), msg, u32)(env, C.byref(module), wasm, len(wasm)))
check(fn('LoadModule', msg, ptr, ptr)(runtime, module))
store = {}; next_id = 0; mem = 0; calls = []; callbacks = []; blocked = False

def keep(value):
    global next_id
    if value is None: return -1
    next_id += 1; store[next_id] = value; return next_id

def string(p,n): return C.string_at(mem+p,n).decode()
def copy(value,p,n):
    assert n == len(value); C.memmove(mem+p,value,n); return 0

def send(r):
    req = store[r]; url = req['url']; calls.append(url)
    if url.endswith('/2858/175519.html'):
        req['body'] = b'<html></html>' if blocked else chapter
    elif 'chapterlog.js' in url: req['body'] = script
    else: raise AssertionError(url)
    return 0

def v(obj): return keep(obj.encode() if isinstance(obj,str) else obj)
def node(obj): return keep(obj)
def setattr_url(r,p,n): store[r]['url'] = string(p,n); return 0

def unexpected(*args): raise AssertionError('unexpected host call')
imports = {
 'std': {'destroy':lambda r:store.pop(r,None), 'buffer_len':lambda r:len(store[r]), 'read_buffer':lambda r,p,n:copy(store[r],p,n)},
 'env': {'print':lambda p,n:print(string(p,n)), 'abort':unexpected,'send_partial_result':unexpected},
 'net': {'init':lambda m:keep({}), 'set_url':setattr_url,'send':send,'get_status_code':lambda r:200,'data_len':lambda r:len(store[r]['body']),'read_data':lambda r,p,n:copy(store[r]['body'],p,n),'send_all':unexpected,'html':unexpected},
 'defaults':{'get':lambda p,n:-1,'set':lambda p,n,k,v:0},
 'html': {'parse':lambda p,n,b,l:keep(BeautifulSoup(string(p,n),'html5lib')), 'size':lambda r:len(store[r]),'get':lambda r,i:node(store[r][i]) if i<len(store[r]) else -1, 'select':lambda r,p,n:keep(store[r].select(string(p,n))), 'select_first':lambda r,p,n:node(store[r].select_one(string(p,n))), 'children':lambda r:keep([el for el in store[r].children if isinstance(el,Tag)]),'child_nodes':lambda r:keep(list(store[r].children)), 'tag_name':lambda r:v(store[r].name),'attr':lambda r,p,n:v(store[r].get(string(p,n),'')), 'has_attr':lambda r,p,n:int(store[r].has_attr(string(p,n))), 'kind':lambda r:5 if isinstance(store[r],Tag) else 2, 'text':lambda r:v(store[r].get_text() if isinstance(store[r],Tag) else str(store[r])), 'class_name':unexpected}}
CB = C.CFUNCTYPE(ptr,ptr,ptr,C.POINTER(C.c_uint64),ptr)
link = fn('LinkRawFunction',msg,ptr,msg,msg,msg,CB)
from ctypes import byref
failure = C.create_string_buffer(b'host replay failed')
for namespace,methods in imports.items():
    for name,method in methods.items():
        ret = name not in ('destroy','abort','print','send_partial_result'); n = len(inspect.signature(method).parameters)
        def wrap(rt,ctx,stack,m,method=method,ret=ret,n=n):
            global mem
            try:
                mem=m; result=method(*[int(stack[i+ret]) & 0xffffffff for i in range(n)])
                if ret: stack[0] = result & 0xffffffff
            except BaseException as e:
                print('callback:',e); return C.addressof(failure)
        callbacks.append(CB(wrap)); check(link(module,namespace.encode(),name.encode(),None,callbacks[-1]))

def call(name,*args):
    f=ptr(); check(fn('FindFunction',msg,C.POINTER(ptr),ptr,msg)(byref(f),runtime,name.encode())); check(fn('CallV',msg,ptr)(f,*args))
    if name=='start': return
    val=u32(); check(fn('GetResultsV',msg,ptr)(f,byref(val))); return val.value

def fetch():
    addr=call('get_page_list',keep(b'\x042858'+bytes(13)),keep(b'\x06175519'+bytes(9)))
    assert addr < 2**31, addr
    m=fn('GetMemory',ptr,ptr,ptr,u32)(runtime,None,0); size=u32.from_address(m+addr).value
    if size==2**32-1: raise ValueError(C.string_at(m+addr+12,u32.from_address(m+addr+8).value-12).decode())
    data=C.string_at(m+addr+8,size-8); assert data[:2]==bytes([1,1]),data[:2]
    i=2; length=0
    while True:
        octet=data[i]; length|=(octet&127)<<(7*(i-2)); i+=1
        if octet<128: break
    text=data[i:i+length].decode(); assert text.startswith('承蒙大家关照') and len(text)>300; return text

call('start'); text=fetch(); print('Decoded text',len(text),'characters; requests',len(calls),flush=True)
blocked=True; assert fetch()==text; print('Handoff preserved original text; requests',len(calls)); assert calls.count('https://www.bilinovel.com/novel/2858/175519.html')==1
