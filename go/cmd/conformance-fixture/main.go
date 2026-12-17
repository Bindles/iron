// Command conformance-fixture runs the Go conformance fixture on loopback.
package main

import (
	"fmt"
	"net"
	"net/http"
	"os"
	"strconv"
	"strings"

	"github.com/Bindles/iron/go/conformance/fixture"
)

func main() {
	if os.Getenv("CONFORMANCE") != "1" {
		fmt.Fprintln(os.Stderr, "conformance-fixture: refusing to start without CONFORMANCE=1")
		os.Exit(1)
	}
	port := 0
	args := os.Args[1:]
	for index := 0; index < len(args); index++ {
		arg := args[index]
		switch {
		case arg == "--port":
			if index+1 >= len(args) {
				fmt.Fprintln(os.Stderr, "conformance-fixture: missing value for --port")
				os.Exit(2)
			}
			parsed, err := strconv.Atoi(args[index+1])
			if err != nil || parsed < 0 || parsed > 65535 {
				fmt.Fprintln(os.Stderr, "conformance-fixture: --port must be 0..65535")
				os.Exit(2)
			}
			port = parsed
			index++
		case strings.HasPrefix(arg, "--port="):
			parsed, err := strconv.Atoi(strings.TrimPrefix(arg, "--port="))
			if err != nil || parsed < 0 || parsed > 65535 {
				fmt.Fprintln(os.Stderr, "conformance-fixture: --port must be 0..65535")
				os.Exit(2)
			}
			port = parsed
		default:
			fmt.Fprintf(os.Stderr, "conformance-fixture: unknown argument %q\n", arg)
			os.Exit(2)
		}
	}
	listener, err := net.Listen("tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err != nil {
		fmt.Fprintf(os.Stderr, "conformance-fixture: %v\n", err)
		os.Exit(1)
	}
	address := listener.Addr().(*net.TCPAddr)
	baseURL := fmt.Sprintf("http://127.0.0.1:%d", address.Port)
	instance, err := fixture.NewWithBaseURL(baseURL)
	if err != nil {
		_ = listener.Close()
		fmt.Fprintf(os.Stderr, "conformance-fixture: %v\n", err)
		os.Exit(1)
	}
	fmt.Printf("conformance-fixture listening on %s fixture_spec=%d\n", baseURL, fixture.SpecVersion)
	server := &http.Server{Handler: instance.Handler()}
	if err := server.Serve(listener); err != nil {
		fmt.Fprintf(os.Stderr, "conformance-fixture: %v\n", err)
		os.Exit(1)
	}
}
