// fit's change-event codecs as a command, for the golden files of akit's (I192b,
// tools/cdc-golden/run.sh): writes crates/akit-sync/src/cdc/testdata/golden-encode.jsonl, records
// of every kind encoded by canal_json (in three zones) and debezium, each line a batch's case
// number in akit's tests' order, the FNV-1a hash of its records' canonical JSON, and the bytes (or
// their hash, or that it failed); and golden-decode.jsonl, TiCDC's recorded messages
// (testdata/ticdc-*.jsonl), hand-made edges and mutations of each (a byte changed, the message
// cut) decoded by canal_json, debezium and ticdc_simple, each line what the records' canonical
// JSON is (or its hash, or that decoding failed). Run with TZ=UTC.
package main

import (
	"bufio"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"hash/fnv"
	"math"
	"math/rand/v2"
	"os"
	"strings"
	"time"

	"github.com/lesismal/fit/config"
	"github.com/lesismal/fit/module"
	fitsync "github.com/lesismal/fit/sync"
	synckafka "github.com/lesismal/fit/sync/kafka"
)

func load(name string, params map[string]any) fitsync.Codec {
	b, _ := json.Marshal(params)
	v, err := config.ParseValue(b, "params")
	if err != nil {
		panic(err)
	}
	m, err := module.Load(fitsync.Codecs, config.ModuleRef{Module: name, Params: v}, nil)
	if err != nil {
		panic(err)
	}
	return m.(fitsync.Codec)
}

func codec(name, zone string) fitsync.Codec {
	p := map[string]any{}
	if zone != "" {
		p["time_zone"] = zone
	}
	if name == "debezium" {
		p = map[string]any{}
	}
	return load(name, p)
}

func f(name string, v fitsync.Value) fitsync.Field { return fitsync.Field{Name: name, Value: v} }

func encodeValues() []fitsync.Value {
	tm := time.Date(2026, 11, 9, 10, 0, 0, 500, time.FixedZone("", 8*3600))
	return []fitsync.Value{
		fitsync.Null(), fitsync.Bool(true), fitsync.Bool(false),
		fitsync.Int(0), fitsync.Int(-5), fitsync.Int(math.MinInt64), fitsync.Int(math.MaxInt64),
		fitsync.Uint(0), fitsync.Uint(math.MaxUint64),
		fitsync.Float(0), fitsync.Float(-1.5), fitsync.Float(1e21), fitsync.Float(1e-7), fitsync.Float(math.SmallestNonzeroFloat64),
		fitsync.Float(math.MaxFloat64), fitsync.Float(math.Copysign(0, -1)),
		fitsync.Decimal("12.30"), fitsync.Decimal("-0.002"), fitsync.Decimal("1e5"), fitsync.Decimal("1E-5"), fitsync.Decimal("0"),
		fitsync.String(""), fitsync.String("plain"), fitsync.String(`q"b\s`), fitsync.String("<a>&b"), fitsync.String("\x00\x1f\t\n"),
		fitsync.String("中文 é"), fitsync.String("  "), fitsync.String("\x7f"), fitsync.String("  "),
		fitsync.Bytes(nil), fitsync.Bytes([]byte{0, 0xff, 0xfe, '<'}),
		fitsync.Time(tm), fitsync.Time(tm.UTC()), fitsync.Time(time.Date(2024, 2, 3, 4, 5, 6, 123456789, time.UTC)), fitsync.Date(2026, 11, 9),
		fitsync.JSON([]byte(`{"a":[1,2.5,"s<"],"b":null}`)), fitsync.JSON([]byte(`" &"`)), fitsync.JSON([]byte(`1e400`)),
		fitsync.Array(), fitsync.Array(fitsync.Int(1), fitsync.Null(), fitsync.String("x"), fitsync.Array(fitsync.Bool(true))),
		fitsync.Map(), fitsync.Map(f("n", fitsync.Map(f("deep", fitsync.Array(fitsync.Map(f("x<", fitsync.Uint(3)))))))),
	}
}

// roundTrip reads r back from its canonical JSON, as akit's test reads it.
func roundTrip(r *fitsync.Record) (*fitsync.Record, string, bool) {
	b, err := r.AppendJSON(nil)
	if err != nil {
		return nil, "", false
	}
	back, err := fitsync.ParseRecord(b)
	if err != nil {
		return nil, "", false
	}
	b2, err := back.AppendJSON(nil)
	if err != nil || string(b2) != string(b) {
		return nil, "", false
	}
	return back, string(b), true
}

type encCase struct {
	Codec string `json:"codec"`
	Zone  string `json:"zone,omitempty"`
	Case  int    `json:"case"`
	In    string `json:"in"`
	Out   string `json:"out,omitempty"`
	Hash  string `json:"hash,omitempty"`
	Err   bool   `json:"err,omitempty"`
}

func writeEncode(path string) {
	out, _ := os.Create(path)
	defer out.Close()
	w := bufio.NewWriter(out)
	defer w.Flush()
	vals := encodeValues()
	var row []fitsync.Field
	for i, v := range vals {
		row = append(row, f("c"+strings.Repeat("x", i%3)+string(rune('a'+i%26)), v))
	}
	full := fitsync.Map(row...)
	ops := []fitsync.Op{fitsync.OpInsert, fitsync.OpUpdate, fitsync.OpDelete, fitsync.OpMessage, fitsync.OpDDL, 0}
	times := []time.Time{{}, time.UnixMilli(1762650000123), time.UnixMilli(-5), time.UnixMicro(1762650000123456)}
	spaces := []string{"shop.items", "nodot", "", "d.t.x", "<d>.\"t\"", "库.表"}
	var recs [][]*fitsync.Record
	for _, op := range ops {
		for _, ct := range times {
			for _, ns := range spaces {
				key := fitsync.Map(f("id", fitsync.Int(3)), f("k2", fitsync.String("b")))
				recs = append(recs,
					[]*fitsync.Record{{Namespace: ns, Op: op, After: full, Before: full, Key: key, CommitTime: ct}},
					[]*fitsync.Record{{Namespace: ns, Op: op, Before: full, Key: key, CommitTime: ct}},
					[]*fitsync.Record{{Namespace: ns, Op: op, After: full, CommitTime: ct}},
					[]*fitsync.Record{{Namespace: ns, Op: op, Key: key, CommitTime: ct}},
					[]*fitsync.Record{{Namespace: ns, Op: op, CommitTime: ct}})
			}
		}
	}
	for _, v := range vals {
		recs = append(recs,
			[]*fitsync.Record{{Namespace: "d.t", Op: fitsync.OpUpdate, After: fitsync.Map(f("v", v)), Before: v}},
			[]*fitsync.Record{{Namespace: "d.t", Op: fitsync.OpInsert, After: v}},
			[]*fitsync.Record{{Namespace: "d.t", Op: fitsync.OpDelete, Before: fitsync.Map(f("v", v)), Key: fitsync.Map(f("v", v))}},
			[]*fitsync.Record{{Namespace: "d.t", Op: fitsync.OpDDL, After: fitsync.Map(f("sql", v))}})
	}
	good := &fitsync.Record{Namespace: "d.t", Op: fitsync.OpInsert, After: fitsync.Map(f("id", fitsync.Int(1)))}
	for _, bad := range []fitsync.Value{fitsync.Float(math.NaN()), fitsync.Float(math.Inf(1)), fitsync.Float(math.Inf(-1)),
		fitsync.Decimal("abc"), fitsync.Decimal("+1"), fitsync.Decimal(".5"), fitsync.Decimal("01"), fitsync.Decimal("1."),
		fitsync.Decimal("1e"), fitsync.Decimal("-"), fitsync.Decimal(""), fitsync.Decimal("1e+"), fitsync.Decimal(" 1"),
		fitsync.Decimal("1 "), fitsync.Decimal("1 2")} {
		recs = append(recs,
			[]*fitsync.Record{good, {Namespace: "d.t", Op: fitsync.OpInsert, After: fitsync.Map(f("v", bad))}, good},
			[]*fitsync.Record{good, {Namespace: "d.t", Op: fitsync.OpDelete, Before: fitsync.Array(bad)}, good},
			[]*fitsync.Record{{Namespace: "d.t", Op: fitsync.OpUpdate, After: fitsync.Map(f("a", fitsync.Array(bad)), f("m", fitsync.Map(f("x", bad))))}})
	}
	recs = append(recs, []*fitsync.Record{good, {Op: fitsync.OpDDL}, good}, []*fitsync.Record{{Op: 0}}, nil,
		[]*fitsync.Record{good, good, {Namespace: "a.b", Op: fitsync.OpUpdate, After: fitsync.Map(f("id", fitsync.Int(2))), Before: fitsync.String("x")}},
		[]*fitsync.Record{{Op: fitsync.OpInsert, After: fitsync.Map(f("big", fitsync.String(strings.Repeat("x<", 40<<10))))}})

	for _, cd := range []struct{ name, zone string }{{"debezium", ""}, {"canal_json", ""}, {"canal_json", "Asia/Shanghai"}, {"canal_json", "America/New_York"}} {
		c := codec(cd.name, cd.zone)
		for n, rs := range recs {
			var in []*fitsync.Record
			var raws []string
			ok := true
			for _, r := range rs {
				back, j, good := roundTrip(r)
				if !good {
					ok = false
					break
				}
				in = append(in, back)
				raws = append(raws, j)
			}
			if !ok {
				continue
			}
			b, err := c.Encode(nil, in)
			e := encCase{Codec: cd.name, Zone: cd.zone, Case: n, In: fnv64(strings.Join(raws, "\n"))}
			if err != nil {
				e.Err = true
			} else if len(b) < 600 {
				e.Out = string(b)
			} else {
				e.Hash = fnv64(string(b))
			}
			line, _ := json.Marshal(e)
			w.Write(line)
			w.WriteByte('\n')
		}
	}
}

type base struct {
	Codec string `json:"codec"`
	Zone  string `json:"zone,omitempty"`
	Msg   string `json:"msg"`
	Key   bool   `json:"key,omitempty"`
	Pre   []int  `json:"pre,omitempty"`
}

type decCase struct {
	Base   *base   `json:"base,omitempty"`
	Of     int     `json:"of"`
	At     int     `json:"at,omitempty"`
	Byte   int     `json:"byte,omitempty"`
	Cut    int     `json:"cut,omitempty"`
	Result string  `json:"result,omitempty"`
	Hash   string  `json:"hash,omitempty"`
}

func decodeOne(b *base, bases []*base, msg []byte) string {
	c := codec(b.Codec, b.Zone)
	for _, i := range b.Pre {
		m, _ := base64.StdEncoding.DecodeString(bases[i].Msg)
		c.Decode(m, func(*fitsync.Record) {})
	}
	if b.Key {
		v, err := c.(synckafka.KeyDecoder).DecodeKey(msg)
		if err != nil {
			return "error"
		}
		j, err := v.MarshalJSON()
		if err != nil {
			return "unwritable"
		}
		return string(j)
	}
	var recs []*fitsync.Record
	if err := c.Decode(msg, func(r *fitsync.Record) { recs = append(recs, r) }); err != nil {
		return "error"
	}
	out := []byte{'['}
	for i, r := range recs {
		if i > 0 {
			out = append(out, ',')
		}
		var err error
		if out, err = r.AppendJSON(out); err != nil {
			return "unwritable"
		}
	}
	return string(append(out, ']'))
}

func fnv64(s string) string {
	h := fnv.New64a()
	h.Write([]byte(s))
	return fmt.Sprintf("%016x", h.Sum64())
}

type sample struct {
	Key   *string `json:"key"`
	Value string  `json:"value"`
}

func samples(path string) []sample {
	b, err := os.ReadFile(path)
	if err != nil {
		panic(err)
	}
	var out []sample
	for _, l := range strings.Split(strings.TrimSpace(string(b)), "\n") {
		var s sample
		if err := json.Unmarshal([]byte(l), &s); err != nil {
			panic(err)
		}
		out = append(out, s)
	}
	return out
}

func writeDecode(path, testdata string) {
	var bases []*base
	add := func(b *base) int {
		bases = append(bases, b)
		return len(bases) - 1
	}
	enc := func(s string) string { return base64.StdEncoding.EncodeToString([]byte(s)) }
	for _, cz := range []struct{ codec, file, zone string }{
		{"canal_json", "ticdc-canal-json.jsonl", ""}, {"canal_json", "ticdc-canal-json.jsonl", "Asia/Shanghai"},
		{"ticdc_simple", "ticdc-simple.jsonl", ""}, {"ticdc_simple", "ticdc-simple.jsonl", "Asia/Shanghai"},
		{"debezium", "ticdc-debezium.jsonl", ""},
	} {
		var prev []int
		for _, s := range samples(testdata + "/" + cz.file) {
			b := &base{Codec: cz.codec, Zone: cz.zone, Msg: enc(s.Value)}
			if cz.codec == "ticdc_simple" {
				b.Pre = append([]int(nil), prev...)
			}
			prev = append(prev, add(b))
			if cz.codec == "debezium" && s.Key != nil {
				add(&base{Codec: "debezium", Msg: enc(*s.Key), Key: true})
			}
		}
	}
	edges := map[string][]string{
		"canal_json": {`{`, `{"type":"QUERYX"}`, `{"type":"INSERT"}`, `{"type":"INSERT","data":{}}`,
			`{"type":"INSERT","data":[1]}`, `{"type":"INSERT","data":[{"a":"1"}],"old":"x"}`, `{"type":"INSERT","data":[{"a":"1"`,
			`{"database":"d","table":"x","pkNames":null,"isDdl":false,"type":"UPDATE","es":1700000000000,
			"mysqlType":{"a":"int(11) unsigned","b":"varbinary(4)","c":"varchar(4)","t":"datetime(3)"},
			"data":[{"a":"5","b":"ÿ\u0001","c":"x","t":"2024-01-02 03:04:05.5"}],"old":[{"c":"y"}]}`,
			`{"Database":"d","TABLE":"t","type":"INSERT","data":[{"a":"1"}],"pkNames":["a"],"pknames":["b"]}`,
			`{"database":"d","table":"t","type":"INSERT","es":1.5,"data":[{"a":"1"}]}`,
			`{"database":"d","table":"t","type":"INSERT","es":"5","data":[{"a":"1"}]}`,
			`{"database":"d","table":"t","type":"INSERT","isDdl":1,"data":[{"a":"1"}]}`,
			`{"database":"d","table":"t","type":"INSERT","mysqlType":{"a":5},"data":[{"a":"1"}]}`,
			`{"database":"d","table":"t","type":"INSERT","mysqlType":{"a":null},"data":[{"a":"1"}]}`,
			`{"database":"d","table":"t","type":"INSERT","_tidb":{"commitTs":-1},"data":[{"a":"1"}]}`,
			`{"database":"d","table":"t","type":"INSERT","_tidb":null,"data":[{"a":"1"}]}`,
			`{"database":"d","table":"t","type":"INSERT","_tidb":5,"data":[{"a":"1"}]}`,
			`{"database":"d","table":"t","type":"INSERT","pkNames":[null,"a"],"data":[{"a":"1"}]}`,
			`{"database":"d","table":"t","type":"DELETE","pkNames":["a","b"],"data":[{"a":"1","b":null},{"a":"2"}]}`,
			`{"database":"d","table":"t","type":"UPDATE","pkNames":["a"],"data":[{"a":"1","b":"2"},{"a":"3"}],"old":[{"b":"9"}]}`,
			`{"isDdl":true,"type":"ALTER","sql":"ALTER TABLE t ADD c INT","database":"d","table":"t","es":5}`,
			`{"database":"d","table":"t","type":"TIDB_WATERMARK","isDdl":false}`,
			`null`, `[]`, `"x"`, `{"type":"INSERT","data":null}`, `{"type":"INSERT","data":[]}`,
			`{"database":"d","table":"t","type":"INSERT","mysqlType":{"i":"int","u":"bigint unsigned","y":"year","b":"bit(3)","f":"float","dd":"decimal(4,2)","da":"date","dt":"datetime","ts":"timestamp(6)","j":"json","g":"geometry","e":"enum('a')","x":"mediumblob","s":"varchar"},
			"data":[{"i":"+5","u":"+5","y":"-3","b":"7","f":"1e400","dd":"1e400","da":"2024-02-30","dt":"2024-02-03 4:05:06,123456789123","ts":"2024-03-10 02:30:00","j":"{\"a\": 1}","g":"é中","e":"a","x":"","s":"ÿ"},
			{"i":"9223372036854775808","u":"-1","y":"x","b":"18446744073709551616","f":"inf","dd":"NaN","da":"2024-2-03","dt":"2024-02-03 24:00:00","ts":"0000-00-00 00:00:00","j":"","g":"","e":"9","x":"Ā","s":"x"},
			{"i":null,"u":1,"y":true,"b":[1],"f":"-Infinity","dd":"+.5","da":"","dt":"2024-02-03 04:05:06.","ts":"2024-11-03 01:30:00.5","j":"[","g":null,"e":"","x":"a","s":""}]}`,
			"{\"database\":\"d\xff\",\"table\":\"t\",\"type\":\"INSERT\",\"data\":[{\"a\":\"\xe2\x82\"}]}",
		},
		"ticdc_simple": {`{`, `{"type":"OTHER"}`, `{"type":"INSERT","database":"a","table":"b"}`, `{"type":"INSERT","data":[1]}`,
			`{"type":"INSERT","data":{"a":1`, `{"type":"UPDATE","data":{"a":"1"},"old":[1]}`,
			`{"type":"CREATE","sql":"CREATE TABLE x.y (a int)","tableSchema":{"schema":"x","table":"y","columns":[{"name":"e","dataType":{"mysqlType":"enum","elements":["p"]}}],"indexes":[{"unique":true,"columns":["e"]}]}}`,
			`{"type":"INSERT","database":"x","table":"y","data":{"e":"0","z":{"location":"Not/AZone","value":"2024-01-01 00:00:00"},"w":{"location":"UTC","value":"bad"}}}`,
			`{"type":"BOOTSTRAP","tableSchema":{"schema":"d","table":"t","columns":[{"name":"id","dataType":{"mysqlType":"bigint","unsigned":true}},{"name":"s","dataType":{"mysqlType":"set","elements":["a","b","c"]}},{"name":"e","dataType":{"mysqlType":"enum","elements":["x","y"]}},{"name":"b","dataType":{"mysqlType":"varbinary"}},{"name":"t","dataType":{"mysqlType":"datetime"}}],"indexes":[{"unique":true,"nullable":true,"columns":["s"]},{"unique":true,"columns":["e"]},{"primary":true,"columns":["id"]}]}}`,
			`{"type":"INSERT","database":"d","table":"t","commitTs":470326864360767496,"data":{"zz":"1","t":"2024-01-02 03:04:05","e":"+2","id":"7","s":"5","b":"AP8=","s2":"x"}}`,
			`{"type":"UPDATE","database":"d","table":"t","commitTs":5,"data":{"id":"7","e":"3","s":"x","b":"!!"},"old":{"id":"6","e":"-1","s":"18446744073709551615","t":{"location":"","value":"2024-01-01 00:00:00.123"}}}`,
			`{"type":"DELETE","database":"d","table":"t","old":{"id":"7","s":"0"}}`,
			`{"type":"DELETE","database":"d","table":"t","data":{"id":"7"}}`,
			`{"type":"WATERMARK","commitTs":5}`, `{"type":"BOOTSTRAP","tableSchema":5}`, `{"type":"BOOTSTRAP","tableSchema":{"columns":[{"name":5}]}}`,
			`{"type":"BOOTSTRAP","tableSchema":{"columns":[null,{"dataType":null}]}}`, `{"type":"INSERT","commitTs":-5,"data":{}}`,
			`{"TYPE":"insert","Database":"d","table":"t","data":{"id":"1"}}`, `{"Type":"INSERT","Database":"d","table":"t","data":{"id":"1"}}`,
			`null`, `{"type":"DROP","sql":"DROP TABLE d.t","database":"d","table":"t","tableSchema":{"schema":"q","table":"r"}}`,
		},
		"debezium": {`{`, `[1]`, `{"op":"x"}`, `{"op":"c","after":{"a":`, `{"schema":{"fields":1},"payload":{}}`,
			`{"op":"c","before":[1,`, `{"payload":[1],"schema":null}`,
			`{"before":null,"after":{"id":3,"v":"x"},"op":"r","ts_ms":5,"source":{"db":"d","schema":"public","table":"t"},"transaction":{"id":"tx1"}}`,
			`{"payload":{"op":"c","after":{"a":1}}}`, `{"payload":{"op":"c","after":{"a":1}},"x":1}`, `{"payload":{"op":"c","after":{"a":1}},"schema":null}`,
			`{"payload":{"op":"c","after":{"a":1}},"schema":{"fields":[{"field":"after","fields":[{"field":"a","name":"io.debezium.time.Date"}]}]}}`,
			`{"payload":{"op":"u","before":{"d":19756,"t":1000,"nt":1500,"zt":"2024-01-02T03:04:05.5+08:00","tm":-3600000,"ut":1500,"j":"{\"a\": 1}","dec":"AeI=","dn":"/g==","bits":"qgI=","by":"AP8=","bad":"!","m":{"x":"AQ=="},"ts2":1700000000000123,"mt":-1},"after":{"d":"x","dec":"!","bits":"AAAAAAAAAAAA","by":5}},
			"schema":{"fields":[{"field":"before","fields":[{"field":"d","name":"io.debezium.time.Date"},{"field":"t","name":"org.apache.kafka.connect.data.Timestamp"},{"field":"nt","name":"io.debezium.time.NanoTimestamp"},{"field":"zt","name":"io.debezium.time.ZonedTimestamp"},{"field":"tm","name":"io.debezium.time.Time"},{"field":"ut","name":"io.debezium.time.MicroTime"},{"field":"j","name":"io.debezium.data.Json"},{"field":"dec","name":"org.apache.kafka.connect.data.Decimal","parameters":{"scale":"2"}},{"field":"dn","name":"org.apache.kafka.connect.data.Decimal","parameters":{"scale":"3"}},{"field":"bits","name":"io.debezium.data.Bits"},{"field":"by","type":"bytes"},{"field":"bad","type":"bytes"},{"field":"m","fields":[{"field":"x","type":"bytes"}]},{"field":"ts2","name":"io.debezium.time.MicroTimestamp"},{"field":"mt","name":"io.debezium.time.NanoTime"}]},
			{"field":"after","fields":[{"field":"d","name":"io.debezium.time.Date"},{"field":"dec","name":"org.apache.kafka.connect.data.Decimal","parameters":{"scale":"x"}},{"field":"bits","name":"io.debezium.data.Bits"},{"field":"by","type":"bytes"}]}]}}`,
			`{"op":"d","before":{"a":1},"source":{"db":"d","table":"t","ts_ms":7,"commit_ts":470326864360767496},"ts_ms":9,"transaction":{"id":"t"}}`,
			`{"op":"c","source":{"ts_ms":1.5}}`, `{"op":"c","source":5}`, `{"op":"c","transaction":null,"ts_ms":-5}`, `{"OP":"c","Source":{"DB":"x","TABLE":"y"}}`,
			`null`, `{"schema":{"fields":[{"parameters":{"scale":1}}]},"payload":{"op":"c"}}`,
		},
	}
	keyEdges := []string{`{`, `{"id":5}`, `{"schema":{"fields":[{"field":"id","type":"bytes"}]},"payload":{"id":"AQ=="}}`, `null`, `5`, `"s"`,
		`{"schema":null,"payload":null}`, `{"payload":{"a":1},"schema":{"type":"struct"}}`}
	for _, name := range []string{"canal_json", "ticdc_simple", "debezium"} {
		var prev []int
		for _, m := range edges[name] {
			b := &base{Codec: name, Msg: enc(m)}
			if name == "ticdc_simple" {
				b.Pre = append([]int(nil), prev...)
			}
			prev = append(prev, add(b))
		}
	}
	for _, k := range keyEdges {
		add(&base{Codec: "debezium", Msg: enc(k), Key: true})
	}
	add(&base{Codec: "canal_json", Zone: "America/New_York", Msg: enc(`{"database":"d","table":"t","type":"INSERT","mysqlType":{"a":"datetime","b":"timestamp"},"data":[{"a":"2024-03-10 02:30:00","b":"2024-11-03 01:30:00"}]}`)})

	out, _ := os.Create(path)
	defer out.Close()
	w := bufio.NewWriter(out)
	defer w.Flush()
	put := func(c decCase) {
		line, _ := json.Marshal(c)
		w.Write(line)
		w.WriteByte('\n')
	}
	rnd := rand.New(rand.NewPCG(192, 2))
	interesting := []byte{'"', '{', '}', '[', ']', ':', ',', '1', '0', '-', 'a', 'n', 'e', '.', '\\', ' ', 0x00, 0xff, 0xc3, 0x80}
	for i, b := range bases {
		msg, _ := base64.StdEncoding.DecodeString(b.Msg)
		put(decCase{Base: b, Of: i, Result: decodeOne(b, bases, msg)})
		n := 24
		if len(msg) > 4096 {
			n = 8
		}
		for j := 0; j < n && len(msg) > 0; j++ {
			m := append([]byte(nil), msg...)
			at := rnd.IntN(len(m))
			by := interesting[rnd.IntN(len(interesting))]
			m[at] = by
			put(decCase{Of: i, At: at + 1, Byte: int(by) + 1, Hash: fnv64(decodeOne(b, bases, m))})
		}
		for j := 0; j < 4 && len(msg) > 1; j++ {
			cut := 1 + rnd.IntN(len(msg)-1)
			put(decCase{Of: i, Cut: cut, Hash: fnv64(decodeOne(b, bases, msg[:cut]))})
		}
	}
}

func main() {
	dir := os.Args[1]
	writeEncode(dir + "/golden-encode.jsonl")
	writeDecode(dir+"/golden-decode.jsonl", os.Args[2])
}
