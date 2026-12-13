// Only trusted local adapters explicitly supplied by the caller may be booted.
// No application is booted during discovery or by the browser API.
import {parentPort,workerData} from 'node:worker_threads';
import {createRequire} from 'node:module';
const rubyRoot=new URL('../../../Codefield-Current/leetcode-extension/',import.meta.url);
const {DefaultRubyVM}=createRequire(new URL('package.json',rubyRoot))('@ruby/wasm-wasi/dist/browser');
const {vm}=await DefaultRubyVM(workerData.module);
vm.eval('require "json"; require "stringio"');
vm.eval(workerData.source);
const data=Buffer.from(JSON.stringify(workerData.request)).toString('hex');
const response=vm.eval(String.raw`
  req = JSON.parse(["${data}"].pack("H*").force_encoding("UTF-8"))
  env = {
    "REQUEST_METHOD" => req.fetch("method"), "SCRIPT_NAME" => "",
    "PATH_INFO" => req.fetch("path"), "QUERY_STRING" => req.fetch("query"),
    "SERVER_NAME" => "localhost", "SERVER_PORT" => "80",
    "SERVER_PROTOCOL" => "HTTP/1.1", "HTTP_COOKIE" => req.fetch("cookie"),
    "rack.url_scheme" => "http", "rack.errors" => StringIO.new,
    "rack.input" => StringIO.new("".b)
  }
  status, headers, body = IronFallback.call(env)
  output = +""
  begin
    body.each do |part|
      raise TypeError unless String === part
      raise RangeError if output.bytesize + part.bytesize > 65536
      output << part
    end
  ensure
    body.close if body.respond_to?(:close)
  end
  JSON.generate([status,headers,output])
`).toString();
parentPort.postMessage(JSON.parse(response));
