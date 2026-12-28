package main

import (
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"time"
)

const appAPI = "https://api.hanasand.com/api/app"

type release struct {
	App, Platform, SHA256 string
	Version               string `json:"latest_version"`
	URL                   string `json:"download_url"`
	Size                  int64  `json:"package_size"`
}

func (r release) filename(platform string) (string, error) {
	name := map[string]string{"macos": "Hanasand-" + r.Version + "-macos.zip", "windows": "Hanasand-Desktop-x64.exe", "linux": "hanasand-desktop_amd64.deb"}[platform]
	if name == "" || r.App != "hanasand-desktop" || r.Platform != platform || !regexp.MustCompile(`^[0-9]+\.[0-9]+\.[0-9]+$`).MatchString(r.Version) || r.URL != appAPI+"/download/"+name || r.Size <= 0 || r.Size > 1<<30 || !regexp.MustCompile(`^[a-f0-9]{64}$`).MatchString(r.SHA256) {
		return "", errors.New("invalid Desktop release metadata")
	}
	return name, nil
}

func (r release) verify(dst io.Writer, src io.Reader) error {
	h := sha256.New()
	n, err := io.Copy(io.MultiWriter(dst, h), io.LimitReader(src, r.Size+1))
	if err != nil {
		return err
	}
	if n != r.Size || fmt.Sprintf("%x", h.Sum(nil)) != r.SHA256 {
		return errors.New("Desktop package failed verification")
	}
	return nil
}

func installDesktop() error {
	platform := runtime.GOOS
	if platform == "darwin" {
		platform = "macos"
	}
	if platform == "linux" {
		if _, err := exec.LookPath("apt-get"); err != nil || runtime.GOARCH != "amd64" {
			return errors.New("Desktop requires x86-64 Debian or Ubuntu on Linux")
		}
	}
	client := http.Client{Timeout: 5 * time.Minute, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	resp, err := client.Get(appAPI + "?platform=" + platform + "&version=0.0.0")
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	var r release
	if resp.StatusCode != 200 || json.NewDecoder(io.LimitReader(resp.Body, 65536)).Decode(&r) != nil {
		return errors.New("Desktop release unavailable")
	}
	name, err := r.filename(platform)
	if err != nil {
		return err
	}
	fmt.Println("Downloading Hanasand Desktop", r.Version)
	dir, err := os.MkdirTemp("", "hanasand-*")
	if err != nil {
		return err
	}
	defer os.RemoveAll(dir)
	path := filepath.Join(dir, name)
	download, err := client.Get(r.URL)
	if err != nil {
		return err
	}
	defer download.Body.Close()
	if download.StatusCode != 200 {
		return fmt.Errorf("Desktop download failed (HTTP %d)", download.StatusCode)
	}
	f, err := os.Create(path)
	if err != nil {
		return err
	}
	if err = errors.Join(r.verify(f, download.Body), f.Close()); err != nil {
		return err
	}
	switch platform {
	case "macos":
		home, err := os.UserHomeDir()
		if err != nil {
			return err
		}
		apps := filepath.Join(home, "Applications")
		dest := filepath.Join(apps, "Hanasand.app")
		for _, target := range []string{"/Applications/Hanasand.app", dest} {
			if _, err = os.Lstat(target); err == nil {
				return fmt.Errorf("already installed at %s, use its updater", target)
			} else if !os.IsNotExist(err) {
				return err
			}
		}
		if err = os.MkdirAll(apps, 0755); err != nil {
			return err
		}
		stage, err := os.MkdirTemp(apps, ".hanasand-*")
		if err != nil {
			return err
		}
		defer os.RemoveAll(stage)
		if err = interactive("/usr/bin/ditto", "-x", "-k", path, stage); err != nil {
			return err
		}
		app := filepath.Join(stage, "Hanasand.app")
		if err = interactive("/usr/bin/codesign", "--verify", "--deep", "--strict", app); err != nil {
			return err
		}
		if err = os.Rename(app, dest); err != nil {
			return err
		}
		fmt.Println("Installed", dest)
	case "windows":
		return interactive(path)
	case "linux":
		return interactive("sudo", "apt-get", "install", path)
	}
	return nil
}

func interactive(program string, args ...string) error {
	cmd := exec.Command(program, args...)
	cmd.Stdin = os.Stdin
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	return cmd.Run()
}
