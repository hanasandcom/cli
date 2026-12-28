package main

import (
	"bufio"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestFiles(t *testing.T) {
	old := input
	defer func() { input = old }()
	input = bufio.NewReader(strings.NewReader("y\ny\ny\ny\nn\ny\n"))
	path := filepath.Join(t.TempDir(), "new.txt")
	a := action{Action: "create", Path: path, Content: "before"}
	if _, err := a.execute(); err != nil {
		t.Fatal(err)
	}
	if _, err := a.execute(); err == nil {
		t.Fatal("overwrote file")
	}
	a.Action = "edit"
	a.Old = "before"
	a.Content = "after"
	if _, err := a.execute(); err != nil {
		t.Fatal(err)
	}
	a.Action = "read"
	if result, err := a.execute(); err != nil || result != "after" {
		t.Fatal(result, err)
	}
	a.Action = "delete"
	if _, err := a.execute(); !errors.Is(err, denied) {
		t.Fatal(err)
	}
	if _, err := a.execute(); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatal(err)
	}
}

func TestDesktopIntegrity(t *testing.T) {
	r := release{App: "hanasand-desktop", Platform: "linux", Version: "1.0.0", Size: 3, URL: appAPI + "/download/hanasand-desktop_amd64.deb", SHA256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}
	if _, err := r.filename("linux"); err != nil {
		t.Fatal(err)
	}
	if err := r.verify(io.Discard, strings.NewReader("abc")); err != nil {
		t.Fatal(err)
	}
	for _, bad := range []string{"xyz", "ab", "abcd"} {
		if r.verify(io.Discard, strings.NewReader(bad)) == nil {
			t.Fatal(bad)
		}
	}
	r.URL = "https://example.org"
	if _, err := r.filename("linux"); err == nil {
		t.Fatal("wrong origin")
	}
}

func TestLivePrompt(t *testing.T) {
	if os.Getenv("HANASAND_SMOKE") != "1" {
		t.Skip("opt-in live API test")
	}
	h := []Message{{"system", instructions}, {"user", "Create hello.txt containing just hello in this directory."}}
	reply, err := chat(http.DefaultClient, h)
	if err != nil {
		t.Fatal(err)
	}
	t.Log(printable(reply))
	if _, ok := parseAction(reply); !ok {
		t.Fatal("expected a proposed action")
	}
}

func TestToolLoop(t *testing.T) {
	old := input
	defer func() { input = old }()
	input = bufio.NewReader(strings.NewReader("yes\n"))
	path := filepath.Join(t.TempDir(), "demo")
	calls := 0
	client := &http.Client{Transport: chatTransport(func(req *http.Request) (*http.Response, error) {
		calls++
		reply := "Done"
		if calls == 1 {
			b, _ := json.Marshal(action{Action: "create", Path: path, Content: "hello"})
			reply = string(b)
		} else {
			b, _ := io.ReadAll(req.Body)
			if !strings.Contains(string(b), "Created") {
				t.Fatal("missing action result")
			}
		}
		b, _ := json.Marshal(map[string]string{"status": "completed", "message": reply})
		return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(string(b)))}, nil
	})}
	h := []Message{{"user", "create demo"}}
	if err := respond(client, &h); err != nil || calls != 2 {
		t.Fatal(err)
	}
	if data, err := os.ReadFile(path); err != nil || string(data) != "hello" {
		t.Fatal(err)
	}
}
