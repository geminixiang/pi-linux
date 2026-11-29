package lib

import "testing"

func TestReverse(t *testing.T) {
	if got := Reverse("a b c"); got != "c b a" {
		t.Fatalf("Reverse = %q", got)
	}
}
