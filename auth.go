package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"time"

	"golang.org/x/term"
)

const identityURL = "https://identity.hanasand.com/api/auth/"

var firstLogin bool

type credentials struct {
	ID    string `json:"id"`
	Token string `json:"token"`
}

// Identity's native password flow returns a bearer session. Only the
// Identity and application API origins should ever receive it.
func (s credentials) RoundTrip(req *http.Request) (*http.Response, error) {
	if req.URL.Scheme != "https" || (req.URL.Host != "identity.hanasand.com" && req.URL.Host != "api.hanasand.com") || req.Host != "" && req.Host != req.URL.Host {
		return nil, errors.New("unexpected Hanasand API origin")
	}
	r := req.Clone(req.Context())
	r.Header.Set("User-Agent", "Hanasand CLI")
	if s.Token != "" {
		r.Header.Set("Authorization", "Bearer "+s.Token)
		r.Header.Set("id", s.ID)
	}
	return http.DefaultTransport.RoundTrip(r)
}

func (s credentials) client() *http.Client {
	return &http.Client{Transport: s, Timeout: 5 * time.Minute, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
}

var errExpired = errors.New("session expired")

func (s credentials) identity(action string, body io.Reader) (credentials, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	method := http.MethodGet
	path := action + "/" + url.PathEscape(s.ID)
	if action == "login" {
		method = http.MethodPost
		path = action
	}
	req, err := http.NewRequestWithContext(ctx, method, identityURL+path, body)
	if err != nil {
		return credentials{}, err
	}
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	resp, err := s.client().Do(req)
	if err != nil {
		return credentials{}, err
	}
	defer resp.Body.Close()
	if action != "login" && resp.StatusCode == 401 {
		return credentials{}, errExpired
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		if action == "login" && (resp.StatusCode == 404 || resp.StatusCode == 401) {
			return credentials{}, errors.New("incorrect username or password")
		}
		return credentials{}, fmt.Errorf("Hanasand %s failed (HTTP %d)", action, resp.StatusCode)
	}
	if action == "logout" {
		return credentials{}, nil
	}
	var next credentials
	if err = json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&next); err != nil || next.ID == "" || next.Token == "" || s.ID != "" && next.ID != s.ID {
		return credentials{}, errors.New("invalid Hanasand session response")
	}
	return next, nil
}

func sessionPath() (string, error) {
	dir, err := os.UserConfigDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, "hanasand", "session.json"), nil
}

func loadSession(path string) (credentials, error) {
	var s credentials
	data, err := os.ReadFile(path)
	if err != nil {
		return s, err
	}
	if json.Unmarshal(data, &s) != nil || s.ID == "" || s.Token == "" {
		return credentials{}, errors.New("invalid saved session, run hanasand logout")
	}
	return s, nil
}

func saveSession(path string, s credentials) error {
	dir := filepath.Dir(path)
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	f, err := os.CreateTemp(dir, ".session-*")
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	if err = json.NewEncoder(f).Encode(s); err != nil {
		f.Close()
		return err
	}
	if err = f.Close(); err != nil {
		return err
	}
	return os.Rename(f.Name(), path)
}

func promptLogin() (credentials, error) {
	name, err := readLine("Hanasand username or email: ")
	if err != nil {
		return credentials{}, err
	}
	if strings.TrimSpace(name) == "" {
		return credentials{}, errors.New("username required")
	}
	fmt.Fprint(os.Stderr, "Password: ")
	pass, err := term.ReadPassword(int(os.Stdin.Fd()))
	fmt.Fprintln(os.Stderr)
	if err != nil {
		return credentials{}, fmt.Errorf("password input requires a terminal: %w", err)
	}
	defer clear(pass)
	body, err := json.Marshal(map[string]string{"username": strings.TrimSpace(name), "password": string(pass)})
	if err != nil {
		return credentials{}, err
	}
	defer clear(body)
	return credentials{}.identity("login", bytes.NewReader(body))
}

func login() (*http.Client, error) {
	firstLogin = false
	path, err := sessionPath()
	if err != nil {
		return nil, err
	}
	saved, err := loadSession(path)
	var s credentials
	if err == nil {
		s, err = saved.identity("token", nil)
	}
	if errors.Is(err, os.ErrNotExist) || errors.Is(err, errExpired) {
		s, err = promptLogin()
		firstLogin = err == nil
	}
	if err != nil {
		return nil, err
	}
	if s != saved {
		if err = saveSession(path, s); err != nil {
			return nil, err
		}
	}
	return s.client(), nil
}

func logout() error {
	path, err := sessionPath()
	if err != nil {
		return err
	}
	s, err := loadSession(path)
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err == nil {
		_, err = s.identity("logout", nil)
	}
	if removeErr := os.Remove(path); removeErr != nil {
		return removeErr
	}
	if err != nil && !errors.Is(err, errExpired) {
		return fmt.Errorf("local session removed, remote logout unconfirmed: %w", err)
	}
	return nil
}
