package main

import (
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"
	"testing"
)

type chatTransport func(*http.Request) (*http.Response, error)

func (f chatTransport) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestChatProtocol(t *testing.T) {
	history := []Message{{Role: "system", Content: "CLI instructions"}, {Role: "user", Content: "show foo.go"}}
	for _, tc := range []struct {
		code       int
		body, want string
	}{
		{200, `{"status":"completed","message":"answer"}`, "answer"},
		{200, `{"status":"connecting","message":"pending"}`, ""},
		{200, `{"status":"blocked","message":"ignored"}`, ""},
		{200, `{"status":"completed","message":""}`, ""},
		{200, `{"status":"completed","message":"bad"} trailing`, ""},
		{401, "", ""}, {429, "", ""}, {500, "", ""},
	} {
		client := &http.Client{Transport: chatTransport(func(r *http.Request) (*http.Response, error) {
			if r.Method != "POST" || r.URL.String() != "https://api.hanasand.com/api/tools/ai" || r.Header.Get("Content-Type") != "application/json" {
				t.Fatal("unexpected AI request")
			}
			var req struct{ Prompt, Context string }
			var transcript []Message
			if json.NewDecoder(r.Body).Decode(&req) != nil || req.Prompt == "" || json.Unmarshal([]byte(req.Context), &transcript) != nil || len(transcript) != 2 || transcript[0].Role != "system" || transcript[1].Content != "show foo.go" {
				t.Fatal("missing conversation")
			}
			return &http.Response{StatusCode: tc.code, Body: io.NopCloser(strings.NewReader(tc.body))}, nil
		})}
		got, err := chat(client, history)
		if got != tc.want || (err != nil) != (tc.want == "") || errors.Is(err, errUnauthorized) != (tc.code == 401) {
			t.Errorf("%v got %q, %v", tc, got, err)
		}
	}
}
