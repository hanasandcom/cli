"""Small isolated maintenance tasks complement the multi-file acceptance scenarios."""
# Each oracle runs in the disposable container while the CLI awaits feedback.
def register(test):
    fixtures = [
        ("unique_order","items","remove duplicates in first-seen order","[3,1,3,2,1]","[3,1,2]"),
        ("flatten","rows","flatten one level of lists","[[],[1,2],[],[3]]","[1,2,3]"),
        ("chunks","items,n","split a list into consecutive slices of length n including a short tail","[1,2,3,4,5],2","[[1,2],[3,4],[5]]"),
        ("rotate","items,k","rotate a list right by k with wraparound, including empty input","[1,2,3],5","[2,3,1]"),
        ("missing","items","return sorted missing integers between min and max","[5,1,3,3]","[2,4]"),
        ("group_sizes","words","map each word length to the number of words of that length","['a','bb','c','']","{1:2,2:1,0:1}"),
        ("invert","mapping","reverse a dictionary, collecting duplicate values into lists of original keys in iteration order","{'a':1,'b':2,'c':1}","{1:['a','c'],2:['b']}"),
        ("moving_mean","items,n","return means of every complete sliding window of size n","[0,1,4,7],2","[0.5,2.5,5.5]"),
        ("transpose","matrix","transpose a rectangular matrix to a list of lists","[[1,2,3],[4,5,6]]","[[1,4],[2,5],[3,6]]"),
        ("merge_ranges","ranges","merge unsorted overlapping closed intervals into sorted tuples, including touching endpoints","[(4,5),(1,3),(3,4),(9,10)]","[(1,5),(9,10)]"),
        ("balanced","text","check balanced nested parentheses and square brackets, ignoring other characters","'([)]'","False"),
        ("first_unique","text","return the first nonrepeated character or None","'aabbccddfgg'","'f'"),
        ("acronym","text","uppercase the initials of whitespace-delimited words","'  lunar   research lab '","'LRL'"),
        ("normalize","text","collapse all whitespace into single spaces, strip and lowercase","'  A\\tB\\n C '","'a b c'"),
        ("redact","text","replace each decimal digit with # preserving other characters","'room 102-A'","'room ###-A'"),
        ("suffix","path","return the lowercase final file extension without dot, empty for dotfiles without extension","'dir.v1/report.CSV'","'csv'"),
        ("lines","text","strip lines and exclude empty lines and lines starting with # after stripping","' a \\n # note\\n\\n b'","['a','b']"),
        ("counts","text","return case-insensitive counts of ASCII alphabetic words ignoring punctuation","'Dog, dog! CAT.'","{'dog':2,'cat':1}"),
        ("encode_runs","text","return consecutive character runs as (character, count) tuples","'aaabbba'","[('a',3),('b',3),('a',1)]"),
        ("unescape","text","decode HTML entities including numeric ones","'a&amp;b&#33;'","'a&b!'"),
        ("gcd","a,b","compute the nonnegative greatest common divisor","-84,30","6"),
        ("is_prime","n","return whether integer n is prime","121","False"),
        ("divisors","n","return the sorted positive divisors of positive n","36","[1,2,3,4,6,9,12,18,36]"),
        ("ceiling","a,b","integer ceiling division without floats for any nonzero b","-7,3","-2"),
        ("distance","a,b","return Manhattan distance between two equal dimension vectors","[-2,4,1],[1,0,1]","7"),
        ("clamp","value,low,high","bound a number to the inclusive interval","-4,-1,3","-1"),
        ("days","a,b","return signed whole days from ISO date a to ISO date b","'2024-02-28','2024-03-01'","2"),
        ("clock","seconds","format nonnegative seconds as HH:MM:SS without wrapping hours at 24","90061","'25:01:01'"),
        ("octets","ip","return whether string ip is valid dotted decimal IPv4 with no leading zeros","'192.168.01.3'","False"),
        ("parse_query","query","parse a URL query string into a dict of lists retaining blank values and decoding escapes","'a=hi+there&a=&x=%23'","{'a':['hi there',''],'x':['#']}"),
        ("digest","text","return lowercase SHA256 hex digest of UTF8 input","'abc'","'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'"),
        ("json_lines","text","parse newline separated JSON records into a list ignoring blank lines","'1\\n\\ntrue\\nnull'","[1,True,None]"),
        ("csv_row","text","parse a single CSV record including quoted commas","'a,\"b,c\",d'","['a','b,c','d']"),
        ("money","cents","format integer cents as signed decimal string with exactly two fraction digits and no currency symbol","-7","'-0.07'"),
        ("sort_version","versions","sort strings containing dotted numeric versions by numeric components ascending","['1.10','1.2','2.0','1.1']","['1.1','1.2','1.10','2.0']"),
    ]
    extra = {'balanced':("'x([a])'",True), 'is_prime':('101',True), 'octets':("'127.0.0.1'",True), 'rotate':('[],2',[]), 'suffix':("'.gitignore'",'')}
    for name,args,desc,inputs,expected in fixtures:
        prompt=f"Implement {name}({args}) in a new utility.py. It must {desc}. Use Python standard library only. Keep the implementation concise and verify it. No prose needed."
        check=f"from utility import {name} as fn\nactual=fn({inputs})\nassert actual == {expected}, f'Unexpected result for {name}: {{actual!r}}'\n"
        if name in extra:
            arg,value=extra[name]
            check+=f"actual=fn({arg})\nassert actual == {value!r}, f'Unexpected edge case result for {name}: {{actual!r}}'\n"
        test(name,prompt,check)
