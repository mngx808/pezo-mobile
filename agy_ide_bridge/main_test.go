package main

import "testing"

func TestEarlyDispatch(t *testing.T) {
	for _, tc := range []struct {
		args []string
		want string
	}{
		{[]string{"relocate-debs", "--unpatch"}, "relocate-debs"},
		{[]string{"termux-mirrors", "list"}, "termux-mirrors"},
		{[]string{"--unpatch"}, ""},
	} {
		if got := earlyMode(tc.args); got != tc.want {
			t.Errorf("got %q, want %q", got, tc.want)
		}
	}
}
