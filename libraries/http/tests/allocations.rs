use testing_support::CountingAllocator;
use xila_http::{HttpRequestBuilder, framing::BodyDecoder, framing::parse_response_head};
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;
#[test]
fn parsing_decoding_and_writers_do_not_allocate() {
    let wire = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
    let before = CountingAllocator::allocations();
    for _ in 0..100 {
        let head = parse_response_head::<32>(wire, false).unwrap().unwrap();
        let mut decoder = BodyDecoder::new(head.body);
        let mut body = *b"5\r\nhello\r\n0\r\n\r\n";
        assert_eq!(decoder.decode(&mut body).unwrap(), 5);
        decoder.finish().unwrap();
        let mut buffer = [0; 128];
        let mut request = HttpRequestBuilder::from_buffer(&mut buffer);
        request
            .add_request("GET", "/", "HTTP/1.1")
            .unwrap()
            .add_header("Host", b"localhost")
            .unwrap()
            .add_body(b"")
            .unwrap();
        #[cfg(feature = "server")]
        {
            use xila_http::server::{EMPTY_HEADER, parse_request_head};
            let mut headers = [EMPTY_HEADER; 1];
            let head = parse_request_head(&buffer, buffer.len(), &mut headers)
                .unwrap()
                .unwrap();
            let writer = head.response_writer();
            writer.write(&mut buffer, 200, &[], b"ok").unwrap();
        }
    }
    assert_eq!(CountingAllocator::allocations() - before, 0);
}
