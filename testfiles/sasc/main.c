/* this source file uses ISO-8859-1 encoding */

int func1(void);
int func2(void);
extern const char const_char_data[];
extern const int const_int_neg;
extern int global_int;
extern char global_char;
extern char *global_str;
extern char __chip global_chip_data[];
extern char global_bss_any[];
extern char __chip global_bss_chip[];
extern char global_iso_едц;
int hello1(int x);
int hello2(int x);

int main(void)
{
    global_int = const_int_neg;
    global_char = const_char_data[1];
    global_str[0] = 'x';
    global_chip_data[0] = 6;
    global_bss_any[0] = 99;
    global_bss_chip[0] = 9;
    global_iso_едц = 21;
    hello1(1);
    hello2(2);
    func1();
    func2();
    return 0;
}
