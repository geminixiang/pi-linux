package main

import (
	"fmt"
	"io"
	"net"
	"net/http"
	"time"
)

func run() (string, error) {
	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		return "", err
	}
	result := make(chan string, 1)
	go func() { result <- "hello step8" }()
	server := &http.Server{Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprint(w, <-result)
	})}
	defer server.Close()
	go server.Serve(listener)
	client := &http.Client{Timeout: 5 * time.Second}
	resp, err := client.Get("http://" + listener.Addr().String())
	if err != nil {
		return "", err
	}
	defer resp.Body.Close()
	body, err := io.ReadAll(resp.Body)
	if err != nil {
		return "", err
	}
	if resp.StatusCode != 200 {
		return "", fmt.Errorf("HTTP %d", resp.StatusCode)
	}
	return string(body), nil
}

func main() {
	body, err := run()
	if err != nil {
		panic(err)
	}
	if body != "hello step8" {
		panic(body)
	}
	fmt.Println(body)
}
