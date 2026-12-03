// loadgen drives one WebDAV/HTTP case at a fixed concurrency over HTTP/1.1 keep-alive and
// prints one JSON line: ops/s, MB/s down and up, latency percentiles, errors.
package main

import (
	"bytes"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const lockBody = `<?xml version="1.0" encoding="utf-8"?>
<D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype><D:owner>bench</D:owner></D:lockinfo>`

type countReader struct {
	r io.Reader
	c *atomic.Int64
}

func (cr countReader) Read(p []byte) (int, error) {
	n, err := cr.r.Read(p)
	cr.c.Add(int64(n))
	return n, err
}

// onlyReader hides bytes.Reader's Len so that net/http sends it chunked.
type onlyReader struct{ r io.Reader }

func (o onlyReader) Read(p []byte) (int, error) { return o.r.Read(p) }

func main() {
	url := flag.String("url", "", "target URL ({w} is the worker's number)")
	mode := flag.String("mode", "get", "get, put, propfind, lock")
	c := flag.Int("c", 64, "connections")
	d := flag.Duration("d", 15*time.Second, "measured time")
	warm := flag.Duration("warm", 3*time.Second, "warm-up time, not measured")
	size := flag.Int("size", 1024, "PUT body size")
	chunked := flag.Bool("chunked", false, "PUT chunked")
	depth := flag.String("depth", "1", "PROPFIND Depth")
	label := flag.String("label", "", "label printed with the result")
	flag.Parse()

	tr := &http.Transport{
		MaxIdleConns:        *c * 2,
		MaxIdleConnsPerHost: *c * 2,
		MaxConnsPerHost:     *c,
		DisableCompression:  true,
		DialContext:         (&net.Dialer{Timeout: 5 * time.Second}).DialContext,
	}
	client := &http.Client{Transport: tr, Timeout: 120 * time.Second}
	body := bytes.Repeat([]byte("x"), *size)

	var measuring, stop atomic.Bool
	var ops, errs, down, up atomic.Int64
	var firstErr atomic.Value
	lats := make([][]time.Duration, *c)

	fail := func(s string) {
		errs.Add(1)
		firstErr.CompareAndSwap(nil, s)
	}
	do := func(req *http.Request, want ...int) (*http.Response, bool) {
		resp, err := client.Do(req)
		if err != nil {
			fail(err.Error())
			return nil, false
		}
		n, _ := io.Copy(io.Discard, resp.Body)
		resp.Body.Close()
		if measuring.Load() {
			down.Add(n)
		}
		for _, w := range want {
			if resp.StatusCode == w {
				return resp, true
			}
		}
		fail(fmt.Sprintf("%s %s: %d", req.Method, req.URL.Path, resp.StatusCode))
		return resp, false
	}

	var wg sync.WaitGroup
	for w := 0; w < *c; w++ {
		wg.Add(1)
		go func(w int) {
			defer wg.Done()
			u := strings.ReplaceAll(*url, "{w}", fmt.Sprint(w))
			for !stop.Load() {
				t0 := time.Now()
				ok := false
				switch *mode {
				case "get":
					req, _ := http.NewRequest("GET", u, nil)
					_, ok = do(req, 200)
				case "propfind":
					req, _ := http.NewRequest("PROPFIND", u, nil)
					req.Header.Set("Depth", *depth)
					_, ok = do(req, 207)
				case "put":
					var upc atomic.Int64
					var r io.Reader = countReader{bytes.NewReader(body), &upc}
					if *chunked {
						r = onlyReader{r}
					}
					req, _ := http.NewRequest("PUT", u, r)
					if *chunked {
						req.ContentLength = -1
					} else {
						req.ContentLength = int64(len(body))
					}
					_, ok = do(req, 201, 204, 200)
					if ok && measuring.Load() {
						up.Add(upc.Load())
					}
				case "lock":
					req, _ := http.NewRequest("LOCK", u, strings.NewReader(lockBody))
					req.Header.Set("Content-Type", "application/xml")
					req.Header.Set("Timeout", "Second-60")
					var resp *http.Response
					resp, ok = do(req, 200, 201)
					if ok {
						tok := resp.Header.Get("Lock-Token")
						ureq, _ := http.NewRequest("UNLOCK", u, nil)
						ureq.Header.Set("Lock-Token", tok)
						_, ok = do(ureq, 204)
					}
				}
				if ok && measuring.Load() {
					ops.Add(1)
					lats[w] = append(lats[w], time.Since(t0))
				}
				if !ok {
					time.Sleep(10 * time.Millisecond)
				}
			}
		}(w)
	}
	time.Sleep(*warm)
	errs.Store(0)
	measuring.Store(true)
	t0 := time.Now()
	time.Sleep(*d)
	measuring.Store(false)
	el := time.Since(t0).Seconds()
	stop.Store(true)
	wg.Wait()

	var all []time.Duration
	for _, l := range lats {
		all = append(all, l...)
	}
	sort.Slice(all, func(i, j int) bool { return all[i] < all[j] })
	pct := func(p float64) float64 {
		if len(all) == 0 {
			return 0
		}
		return float64(all[int(float64(len(all)-1)*p)].Microseconds()) / 1000
	}
	fe, _ := firstErr.Load().(string)
	out := map[string]any{
		"label":     *label,
		"ops_s":     float64(ops.Load()) / el,
		"down_MB_s": float64(down.Load()) / el / 1e6,
		"up_MB_s":   float64(up.Load()) / el / 1e6,
		"p50_ms":    pct(0.50),
		"p99_ms":    pct(0.99),
		"errors":    errs.Load(),
		"first_err": fe,
	}
	b, _ := json.Marshal(out)
	fmt.Println(string(b))
	if ops.Load() == 0 {
		os.Exit(1)
	}
}
