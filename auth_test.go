package main

import (
	"io"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

type identityMock func(*http.Request) (*http.Response, error)

func (f identityMock) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestIdentitySession(t *testing.T) {
	old := http.DefaultTransport
	defer func() { http.DefaultTransport = old }()
	calls := 0
	http.DefaultTransport = identityMock(func(r *http.Request) (*http.Response, error) {
		calls++
		if r.URL.Host != "identity.hanasand.com" {
			t.Fatal("unexpected host")
		}
		switch calls {
		case 1:
			if r.Method != "POST" || r.URL.Path != "/api/auth/login" || r.Header.Get("Authorization") != "" {
				t.Fatal("login request")
			}
		case 2, 3:
			if r.Header.Get("Authorization") != "Bearer sample" || r.Header.Get("id") != "user" {
				t.Fatal("missing credentials")
			}
		default:
			t.Fatal("unexpected request")
		}
		status := 200
		if calls == 3 {
			status = 401
		}
		return &http.Response{StatusCode: status, Body: io.NopCloser(strings.NewReader(`{"id":"user","token":"sample"}`))}, nil
	})
	s, err := credentials{}.identity("login", strings.NewReader("{}"))
	if err != nil {
		t.Fatal(err)
	}
	p := filepath.Join(t.TempDir(), "cli", "session.json")
	if err = saveSession(p, s); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(p)
	if err != nil || runtime.GOOS != "windows" && info.Mode().Perm() != 0600 {
		t.Fatal("session permissions")
	}
	saved, err := loadSession(p)
	if err != nil || saved != s {
		t.Fatal("session persistence")
	}
	if _, err = s.identity("token", nil); err != nil {
		t.Fatal(err)
	}
	if _, err = s.identity("logout", nil); err != errExpired {
		t.Fatal(err)
	}
	for _, target := range []string{"https://api.hanasand.com.example.org", "http://api.hanasand.com"} {
		if _, err = s.client().Get(target); err == nil {
			t.Fatal("accepted untrusted origin")
		}
	}
}
