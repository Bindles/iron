// Command conformance is the shared conformance runner for the Go host.
package main

import (
	"os"

	"github.com/Bindles/iron/go/conformance"
)

func main() {
	os.Exit(conformance.Main(os.Args[1:]))
}
