#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // Every decoder is a pure function over untrusted bytes. Queueing a frame
    // through StreamReader also exercises the head/body order state machine.
    let _ = hotreload::protocol::decode_request(data);
    let _ = hotreload::protocol::decode_response(data);
    let _ = hotreload::protocol::decode_stream_frame(data);
    let mut reader = hotreload::protocol::StreamReader::default();
    let _ = reader.push(data);
});
