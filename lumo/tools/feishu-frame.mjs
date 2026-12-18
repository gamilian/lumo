import protobuf from "protobufjs";
export const Frame = protobuf
  .parse(
    'syntax="proto2";message Header {required string key=1; required string value=2;} message Frame {required uint64 seq=1; required uint64 log=2;required int32 service=3;required int32 method=4;repeated Header headers=5;optional bytes payload=8;}',
  )
  .root.lookupType("Frame");
export function frame(data, seq) {
  const h = {
    type: "event",
    message_id: "transport" + seq,
    sum: "1",
    seq: "0",
    trace_id: "local",
  };
  return Frame.encode({
    seq,
    log: seq,
    method: 1,
    service: 1,
    headers: Object.entries(h).map(([key, value]) => ({ key, value })),
    payload: Buffer.from(JSON.stringify(data)),
  }).finish();
}
