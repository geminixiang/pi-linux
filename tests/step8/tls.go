// Standalone HTTP/TLS diagnostic; build with the Step 8 Alpine Go package.
package main

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptrace"
	"os"
	"time"
)

func main() {
	url := flag.String("url", "https://proxy.golang.org/rsc.io/quote/@v/v1.5.2.info", "request URL")
	ca := flag.String("ca", "", "trust this PEM CA for the local control")
	listen := flag.String("listen", "", "serve a TLS control on this address")
	cert := flag.String("cert", "", "server certificate PEM")
	key := flag.String("key", "", "server key PEM")
	flag.Parse()
	if *listen != "" {
		ln, err := net.Listen("tcp4", *listen)
		if err != nil {
			panic(err)
		}
		fmt.Println(ln.Addr())
		srv := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
			fmt.Fprintln(w, "step8 TLS control")
		})}
		panic(srv.ServeTLS(ln, *cert, *key))
	}
	t := http.DefaultTransport.(*http.Transport).Clone()
	if *ca != "" {
		pem, err := os.ReadFile(*ca)
		if err != nil {
			panic(err)
		}
		pool := x509.NewCertPool()
		if !pool.AppendCertsFromPEM(pem) {
			panic("invalid CA PEM")
		}
		t.TLSClientConfig = &tls.Config{RootCAs: pool}
	}
	start := time.Now()
	log := func(format string, args ...any) {
		fmt.Fprintf(os.Stderr, "%8s ", time.Since(start).Round(time.Millisecond))
		fmt.Fprintf(os.Stderr, format+"\n", args...)
	}
	trace := &httptrace.ClientTrace{
		DNSDone:           func(i httptrace.DNSDoneInfo) { log("DNS %v %v", i.Addrs, i.Err) },
		ConnectStart:      func(net, addr string) { log("connect start %s %s", net, addr) },
		ConnectDone:       func(net, addr string, err error) { log("connect done %s %s %v", net, addr, err) },
		TLSHandshakeStart: func() { log("TLS start") },
		TLSHandshakeDone: func(s tls.ConnectionState, err error) {
			log("TLS done version=%x cipher=%x alpn=%q %v", s.Version, s.CipherSuite, s.NegotiatedProtocol, err)
		},
		GotFirstResponseByte: func() { log("HTTP first byte") },
	}
	req, err := http.NewRequestWithContext(httptrace.WithClientTrace(context.Background(), trace), http.MethodGet, *url, nil)
	if err != nil {
		panic(err)
	}
	client := &http.Client{Transport: t, Timeout: 25 * time.Second}
	resp, err := client.Do(req)
	if err != nil {
		log("%v", err)
		os.Exit(1)
	}
	defer resp.Body.Close()
	fmt.Println(resp.Status)
	if _, err := io.Copy(os.Stdout, resp.Body); err != nil {
		log("%v", err)
		os.Exit(1)
	}
}
