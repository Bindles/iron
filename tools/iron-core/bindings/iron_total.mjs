export async function load(bytes){
  const {instance:{exports:api}}=await WebAssembly.instantiate(bytes);
  return xs=>{
    if(!Array.isArray(xs)||xs.length>1024)throw TypeError('invalid');
    for(const x of xs)if(!Number.isInteger(x)||x< -2147483648||x>2147483647)throw TypeError('invalid');
    const ptr=api.buffer();
    new Int32Array(api.memory.buffer,ptr,xs.length).set(xs);
    const n=Number(api.iron_solve(ptr,xs.length));
    if(n< -2147483648||n>2147483647)throw RangeError('overflow');
    return n;
  };
}
